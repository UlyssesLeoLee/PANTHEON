//! Read-only adapter that presents a PITHOS (PolyDB V1) write-ahead log as tables.
//!
//! Every request re-reads the log with a read-only handle. Damaged data is always an error:
//! nothing is guessed, repaired or skipped.

use crate::{ApiError, Column, QueryResponse, Schema, TableInfo};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, fs, io::Read, path::{Path, PathBuf}};

/// Largest WAL file the workbench will load.
pub const MAX_WAL_BYTES: u64 = 256 * 1024 * 1024;
/// Largest single record payload, the same limit PITHOS applies when writing.
pub const MAX_PAYLOAD: usize = 4 * 1024 * 1024;

const MAGIC: &[u8; 4] = b"PDB1";
const RECORD_HEADER: usize = 11;
const GRAMMAR: &str = r#"Supported: SELECT * | key | value FROM "<store>/<namespace>" [WHERE key = 'text' | key LIKE 'prefix%'] [LIMIT n]"#;

type Entries = BTreeMap<String, Vec<u8>>;
type Namespaces = BTreeMap<String, Entries>;

pub(crate) struct Store { pub name: String, pub path: PathBuf }

/// True when the path has the extension `wal`, in any letter case.
pub fn is_wal_name(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("wal"))
}

/// True when the file starts with the PITHOS frame magic.
pub fn has_wal_magic(path: &Path) -> bool {
    let mut magic = [0u8; 4];
    fs::File::open(path).and_then(|mut file| file.read_exact(&mut magic)).is_ok() && &magic == MAGIC
}

/// Lists each live namespace of each store as one table.
pub fn inspect(root: &Path) -> Result<Schema, ApiError> {
    let mut tables = Vec::new();
    for store in discover(root)? {
        for namespace in load(&store.path, MAX_WAL_BYTES)?.into_keys() {
            tables.push(TableInfo { name: format!("{}/{namespace}", store.name), columns: columns(), foreign_keys: Vec::new(), view: false, sql_name: None });
        }
    }
    Ok(Schema { database: format!("PITHOS · {}", root_label(root)), tables })
}

/// Runs one statement of the supported read-only SQL subset.
pub fn run_query(root: &Path, sql: &str, requested_limit: Option<usize>) -> Result<QueryResponse, ApiError> {
    let query = Parser::parse(sql)?;
    let entries = find_table(root, &query.table)?;
    let cap = requested_limit.unwrap_or(200).clamp(1, 1000);
    let wanted = query.limit.unwrap_or(usize::MAX);

    let mut matches: Box<dyn Iterator<Item = (&String, &Vec<u8>)>> = match &query.predicate {
        Predicate::All => Box::new(entries.iter()),
        Predicate::Equals(key) => Box::new(entries.get_key_value(key).into_iter()),
        Predicate::Prefix(prefix) => Box::new(entries.range(prefix.clone()..).take_while(move |(key, _)| key.starts_with(prefix))),
    };
    let rows = matches.by_ref().take(cap.min(wanted)).map(|(key, value)| {
        query.projection.iter().map(|field| match field {
            Field::Key => Value::String(key.clone()),
            Field::Value => cell(value),
        }).collect()
    }).collect();
    // A SQL LIMIT at or below the cap is the caller's own choice, not a truncation.
    let truncated = wanted > cap && matches.next().is_some();
    Ok(QueryResponse { columns: query.projection.iter().map(|field| field.name().to_string()).collect(), rows, truncated })
}

fn columns() -> Vec<Column> {
    vec![
        Column { name: "key".into(), data_type: "TEXT".into(), not_null: true, primary_key: true },
        Column { name: "value".into(), data_type: "BLOB".into(), not_null: true, primary_key: false },
    ]
}

fn cell(value: &[u8]) -> Value {
    Value::String(std::str::from_utf8(value).map_or_else(|_| format!("[BLOB {} bytes]", value.len()), str::to_string))
}

pub(crate) fn root_label(root: &Path) -> String {
    root.file_name().map_or_else(|| root.display().to_string(), |name| name.to_string_lossy().into_owned())
}

pub(crate) fn file_error(path: &Path, reason: impl std::fmt::Display) -> ApiError {
    ApiError::Database(format!("{}: {reason}", path.display()))
}

// ---- Store discovery ----

pub(crate) fn discover(root: &Path) -> Result<Vec<Store>, ApiError> {
    let metadata = fs::metadata(root).map_err(|e| file_error(root, e))?;
    if !metadata.is_dir() { return Ok(vec![store(root.to_path_buf())]); }
    let stores = list_stores(root)?;
    let data = root.join("data");
    if stores.is_empty() && data.is_dir() { return list_stores(&data); }
    Ok(stores)
}

fn list_stores(directory: &Path) -> Result<Vec<Store>, ApiError> {
    let mut stores = Vec::new();
    for entry in fs::read_dir(directory).map_err(|e| file_error(directory, e))? {
        let path = entry.map_err(|e| file_error(directory, e))?.path();
        if is_wal_name(&path) && path.is_file() { stores.push(store(path)); }
    }
    stores.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(stores)
}

fn store(path: PathBuf) -> Store {
    Store { name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), path }
}

fn find_table(root: &Path, table: &str) -> Result<Entries, ApiError> {
    let stores = discover(root)?;
    // A file stem never contains a slash, so the first one always ends the store name.
    if let Some((name, namespace)) = table.split_once('/') {
        if let Some(found) = stores.iter().find(|store| store.name == name) {
            if let Some(entries) = load(&found.path, MAX_WAL_BYTES)?.remove(namespace) { return Ok(entries); }
        }
    }
    let mut available = Vec::new();
    for store in &stores {
        available.extend(load(&store.path, MAX_WAL_BYTES)?.into_keys().map(|namespace| format!("\"{}/{namespace}\"", store.name)));
    }
    let available = if available.is_empty() { "none".to_string() } else { available.join(", ") };
    Err(ApiError::Unsupported(format!("Unknown table \"{table}\". Available tables: {available}")))
}

// ---- WAL decoding ----

fn load(path: &Path, max_bytes: u64) -> Result<Namespaces, ApiError> {
    replay(&read_file(path, max_bytes)?).map_err(|damage| file_error(path, damage))
}

pub(crate) fn read_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>, ApiError> {
    let file = fs::File::open(path).map_err(|e| file_error(path, e))?;
    let mut bytes = Vec::new();
    // Reading one byte past the limit also catches a file that grows while it is read.
    file.take(max_bytes + 1).read_to_end(&mut bytes).map_err(|e| file_error(path, e))?;
    if bytes.len() as u64 > max_bytes { return Err(file_error(path, format!("WAL file exceeds the {max_bytes} byte limit"))); }
    Ok(bytes)
}

fn replay(bytes: &[u8]) -> Result<Namespaces, Damage> {
    let mut live = Namespaces::new();
    for record in records(bytes) {
        let record = record?;
        if !record.delete {
            live.entry(record.namespace.into()).or_default().insert(record.key.into(), record.value.to_vec());
        } else if let Some(entries) = live.get_mut(record.namespace) {
            entries.remove(record.key);
            if entries.is_empty() { live.remove(record.namespace); }
        }
    }
    Ok(live)
}

/// One intact operation; its frame occupies the bytes `offset..end`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Record<'a> { pub offset: usize, pub end: usize, pub delete: bool, pub namespace: &'a str, pub key: &'a str, pub value: &'a [u8] }

/// The first unreadable frame. Everything before `offset` is intact.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Damage { pub offset: usize, pub reason: &'static str }

impl std::fmt::Display for Damage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "{} at byte {}", self.reason, self.offset) }
}

/// Decodes frames in log order and stops after the first damaged one.
pub(crate) fn records(bytes: &[u8]) -> impl Iterator<Item = Result<Record<'_>, Damage>> {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        if cursor >= bytes.len() { return None; }
        let offset = cursor;
        let record = decode(bytes, offset).map_err(|reason| Damage { offset, reason });
        cursor = record.as_ref().map_or(bytes.len(), |record| record.end);
        Some(record)
    })
}

fn decode(bytes: &[u8], offset: usize) -> Result<Record<'_>, &'static str> {
    let rest = &bytes[offset..];
    if rest.len() < 12 { return Err("truncated WAL entry"); }
    if &rest[..4] != MAGIC { return Err("invalid WAL magic"); }
    let length = read_u32(rest, 4);
    if length > MAX_PAYLOAD { return Err("oversized WAL entry"); }
    if rest.len() - 12 < length { return Err("truncated WAL entry"); }
    let payload = &rest[8..8 + length];
    if read_u32(rest, 8 + length) != crc32(payload) as usize { return Err("WAL checksum mismatch"); }
    if payload.len() < RECORD_HEADER { return Err("corrupt record: too short"); }
    let namespace_length = u16::from_le_bytes([payload[1], payload[2]]) as usize;
    let key_length = read_u32(payload, 3);
    let value_length = read_u32(payload, 7);
    let total = [namespace_length, key_length, value_length].iter().try_fold(RECORD_HEADER, |sum, part| sum.checked_add(*part));
    if total != Some(payload.len()) { return Err("corrupt record: length mismatch"); }
    let (namespace, tail) = payload[RECORD_HEADER..].split_at(namespace_length);
    let (key, value) = tail.split_at(key_length);
    let namespace = std::str::from_utf8(namespace).map_err(|_| "corrupt record: namespace is not UTF-8")?;
    let key = std::str::from_utf8(key).map_err(|_| "corrupt record: key is not UTF-8")?;
    if namespace.is_empty() || key.is_empty() { return Err("corrupt record: empty namespace or key"); }
    let delete = match payload[0] {
        1 => false,
        2 if value.is_empty() => true,
        2 => return Err("corrupt record: delete carries a value"),
        _ => return Err("corrupt record: unknown operation"),
    };
    Ok(Record { offset, end: offset + 12 + length, delete, namespace, key, value })
}

fn read_u32(bytes: &[u8], at: usize) -> usize {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 { crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg()); bit += 1; }
        table[index] = crc;
        index += 1;
    }
    table
};

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |crc, byte| (crc >> 8) ^ CRC_TABLE[((crc ^ u32::from(*byte)) & 0xff) as usize])
}

// ---- Query language ----

#[derive(Debug, Clone, Copy)]
enum Field { Key, Value }
impl Field { fn name(self) -> &'static str { match self { Self::Key => "key", Self::Value => "value" } } }

#[derive(Debug)]
enum Predicate { All, Equals(String), Prefix(String) }

#[derive(Debug)]
struct Query { projection: Vec<Field>, table: String, predicate: Predicate, limit: Option<usize> }

#[derive(Debug, PartialEq)]
enum Token { Word(String), Quoted(String), Text(String), Symbol(char) }

fn unsupported(reason: impl std::fmt::Display) -> ApiError {
    ApiError::Unsupported(format!("Unsupported PITHOS query: {reason}. {GRAMMAR}"))
}

fn tokenize(sql: &str) -> Result<Vec<Token>, ApiError> {
    let mut tokens = Vec::new();
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '*' | ',' | '=' | ';' => tokens.push(Token::Symbol(c)),
            '\'' | '"' => {
                let mut text = String::new();
                loop {
                    match chars.next() {
                        Some(next) if next != c => text.push(next),
                        Some(_) if chars.next_if_eq(&c).is_some() => text.push(c),
                        Some(_) => break,
                        None => return Err(unsupported(if c == '"' { "unterminated quoted name" } else { "unterminated string" })),
                    }
                }
                tokens.push(if c == '"' { Token::Quoted(text) } else { Token::Text(text) });
            }
            c if c.is_ascii_alphanumeric() || c == '_' => {
                let mut word = String::from(c);
                while let Some(next) = chars.next_if(|next| next.is_ascii_alphanumeric() || *next == '_') { word.push(next); }
                tokens.push(Token::Word(word));
            }
            c => return Err(unsupported(format!("unexpected character {c:?}"))),
        }
    }
    Ok(tokens)
}

struct Parser { tokens: std::iter::Peekable<std::vec::IntoIter<Token>> }

impl Parser {
    fn parse(sql: &str) -> Result<Query, ApiError> {
        let mut parser = Self { tokens: tokenize(sql)?.into_iter().peekable() };
        parser.expect_word("SELECT")?;
        let projection = parser.projection()?;
        parser.expect_word("FROM")?;
        let Some(Token::Quoted(table)) = parser.tokens.next() else { return Err(unsupported("the table name must be in double quotes")) };
        let predicate = if parser.accept_word("WHERE") { parser.predicate()? } else { Predicate::All };
        let limit = if parser.accept_word("LIMIT") { Some(parser.limit()?) } else { None };
        parser.tokens.next_if_eq(&Token::Symbol(';'));
        if parser.tokens.next().is_some() { return Err(unsupported("unexpected text after the statement")); }
        Ok(Query { projection, table, predicate, limit })
    }
    fn accept_word(&mut self, keyword: &str) -> bool {
        self.tokens.next_if(|token| matches!(token, Token::Word(word) if word.eq_ignore_ascii_case(keyword))).is_some()
    }
    fn expect_word(&mut self, keyword: &str) -> Result<(), ApiError> {
        if self.accept_word(keyword) { Ok(()) } else { Err(unsupported(format!("expected {keyword}"))) }
    }
    fn projection(&mut self) -> Result<Vec<Field>, ApiError> {
        if self.tokens.next_if_eq(&Token::Symbol('*')).is_some() { return Ok(vec![Field::Key, Field::Value]); }
        let mut fields = vec![self.column()?];
        while self.tokens.next_if_eq(&Token::Symbol(',')).is_some() { fields.push(self.column()?); }
        Ok(fields)
    }
    fn column(&mut self) -> Result<Field, ApiError> {
        match self.tokens.next() {
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("key") => Ok(Field::Key),
            Some(Token::Word(word)) if word.eq_ignore_ascii_case("value") => Ok(Field::Value),
            Some(Token::Word(word)) => Err(unsupported(format!("unknown column {word}, valid columns are key and value"))),
            _ => Err(unsupported("expected a column, valid columns are key and value")),
        }
    }
    fn predicate(&mut self) -> Result<Predicate, ApiError> {
        if !matches!(self.column()?, Field::Key) { return Err(unsupported("WHERE only supports the key column")); }
        if self.tokens.next_if_eq(&Token::Symbol('=')).is_some() { return self.text().map(Predicate::Equals); }
        self.expect_word("LIKE")?;
        let pattern = self.text()?;
        match pattern.strip_suffix('%') {
            Some(prefix) if !prefix.contains('%') => Ok(Predicate::Prefix(prefix.to_string())),
            _ => Err(unsupported("LIKE needs exactly one % and it must be the last character")),
        }
    }
    fn text(&mut self) -> Result<String, ApiError> {
        match self.tokens.next() { Some(Token::Text(text)) => Ok(text), _ => Err(unsupported("expected a string in single quotes")) }
    }
    fn limit(&mut self) -> Result<usize, ApiError> {
        match self.tokens.next() {
            Some(Token::Word(word)) => word.parse().map_err(|_| unsupported("LIMIT must be a non-negative integer")),
            _ => Err(unsupported("LIMIT must be a non-negative integer")),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    pub(crate) fn frame(payload: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend((payload.len() as u32).to_le_bytes());
        out.extend(payload);
        out.extend(crc32(payload).to_le_bytes());
        out
    }
    pub(crate) fn record(op: u8, namespace: &[u8], key: &[u8], value: &[u8]) -> Vec<u8> {
        let mut out = vec![op];
        out.extend((namespace.len() as u16).to_le_bytes());
        out.extend((key.len() as u32).to_le_bytes());
        out.extend((value.len() as u32).to_le_bytes());
        out.extend([namespace, key, value].concat());
        out
    }
    fn put(namespace: &str, key: &str, value: &[u8]) -> Vec<u8> { frame(&record(1, namespace.as_bytes(), key.as_bytes(), value)) }
    fn delete(namespace: &str, key: &str) -> Vec<u8> { frame(&record(2, namespace.as_bytes(), key.as_bytes(), b"")) }
    fn root(files: &[(&str, Vec<u8>)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files { fs::write(dir.path().join(name), bytes).unwrap(); }
        dir
    }
    fn kv(entries: &[(&str, &[u8])]) -> tempfile::TempDir {
        root(&[("kv.wal", entries.iter().flat_map(|(key, value)| put("app", key, value)).collect())])
    }
    fn names(path: &Path) -> Vec<String> { inspect(path).unwrap().tables.into_iter().map(|table| table.name).collect() }
    fn keys(path: &Path, tail: &str) -> Vec<String> {
        let result = run_query(path, &format!("SELECT key FROM \"kv/app\" {tail}"), None).unwrap();
        result.rows.into_iter().map(|row| row[0].as_str().unwrap().to_string()).collect()
    }
    fn fixture(name: &str) -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pithos").join(name) }
    fn database_error<T: std::fmt::Debug>(result: Result<T, ApiError>) -> String {
        match result { Err(ApiError::Database(message)) => message, other => panic!("expected a Database error, got {other:?}") }
    }
    fn unsupported_error(result: Result<QueryResponse, ApiError>) -> String {
        match result { Err(ApiError::Unsupported(message)) => message, Err(other) => panic!("expected Unsupported, got {other:?}"), Ok(_) => panic!("expected Unsupported, got rows") }
    }
    /// Asserts that `bytes` is rejected with `reason` and that the message names the file.
    fn assert_corrupt(bytes: Vec<u8>, reason: &str) {
        let dir = root(&[("kv.wal", bytes)]);
        let message = database_error(load(&dir.path().join("kv.wal"), MAX_WAL_BYTES));
        assert!(message.contains(reason) && message.contains("kv.wal"), "{message}");
    }

    #[test] fn crc32_reference_vector() { assert_eq!(crc32(b"123456789"), 0xcbf4_3926); }

    #[test] fn golden_kv_wal_matches_real_polydb_output() {
        let live = load(&fixture("kv.wal"), MAX_WAL_BYTES).unwrap();
        let expected: Namespaces = [
            ("app".to_string(), [("user:1".to_string(), b"Ada Lovelace".to_vec()), ("user:2".to_string(), "日本語".as_bytes().to_vec())].into()),
            ("demo".to_string(), [("hello".to_string(), b"world".to_vec())].into()),
        ].into();
        assert_eq!(live, expected);
    }
    #[test] fn golden_document_wal_matches_real_polydb_output() {
        let result = run_query(&fixture("document.wal"), "SELECT value FROM \"document/app\" WHERE key = 'doc:1'", None).unwrap();
        assert_eq!(result.rows, vec![vec![Value::String(r#"{"title":"PANTHEON","tags":["db"]}"#.into())]]);
    }
    #[test] fn last_write_wins_and_delete_removes_key() {
        let live = replay(&[put("app", "k", b"1"), put("app", "k", b"2"), put("app", "gone", b"x"), delete("app", "gone"), put("old", "k", b"x"), delete("old", "k"), delete("never", "k")].concat()).unwrap();
        assert_eq!(live, [("app".to_string(), [("k".to_string(), b"2".to_vec())].into())].into());
    }
    #[test] fn inspect_maps_namespaces_to_tables() {
        let dir = root(&[("kv.wal", put("app", "k", b"v")), ("document.wal", put("app", "k", b"v"))]);
        let schema = inspect(dir.path()).unwrap();
        assert_eq!(names(dir.path()), ["document/app", "kv/app"]);
        for table in &schema.tables {
            let columns: Vec<_> = table.columns.iter().map(|c| (c.name.as_str(), c.data_type.as_str(), c.not_null, c.primary_key)).collect();
            assert_eq!(columns, [("key", "TEXT", true, true), ("value", "BLOB", true, false)]);
            assert!(table.foreign_keys.is_empty());
        }
    }
    #[test] fn inspect_empty_directory_and_data_subdirectory_fallback() {
        let dir = root(&[]);
        assert!(names(dir.path()).is_empty());
        fs::create_dir(dir.path().join("data")).unwrap();
        assert!(names(dir.path()).is_empty());
        fs::write(dir.path().join("data/kv.wal"), put("app", "k", b"v")).unwrap();
        assert_eq!(names(dir.path()), ["kv/app"]);
        fs::write(dir.path().join("top.wal"), b"").unwrap();
        assert!(names(dir.path()).is_empty(), "an own WAL file disables the fallback");
    }
    #[test] fn inspect_single_wal_file_and_extension_case() {
        let dir = root(&[("store.WAL", put("app", "k", b"v")), ("other.wal", put("app", "k", b"v"))]);
        assert_eq!(names(&dir.path().join("store.WAL")), ["store/app"]);
    }
    #[test] fn inspect_ignores_foreign_files() {
        let dir = root(&[("kv.wal", put("app", "k", b"v")), ("notes.txt", b"hello".to_vec())]);
        fs::create_dir(dir.path().join("x.wal")).unwrap();
        fs::create_dir(dir.path().join("deep")).unwrap();
        fs::write(dir.path().join("deep/kv.wal"), put("deep", "k", b"v")).unwrap();
        assert_eq!(names(dir.path()), ["kv/app"]);
    }
    #[test] fn select_star_returns_ordered_rows_and_blob_marker() {
        let dir = kv(&[("c", b""), ("a", b"text"), ("b", &[0xff, 0, 0xfe])]);
        let result = run_query(dir.path(), "SELECT * FROM \"kv/app\"", None).unwrap();
        assert_eq!(result.columns, ["key", "value"]);
        assert_eq!(serde_json::json!(result.rows), serde_json::json!([["a", "text"], ["b", "[BLOB 3 bytes]"], ["c", ""]]));
        assert!(!result.truncated);
    }
    #[test] fn where_key_equals() {
        let dir = kv(&[("user:1", b"Ada"), ("user:10", b"Bob")]);
        assert_eq!(keys(dir.path(), "WHERE key = 'user:1'"), ["user:1"]);
        assert!(keys(dir.path(), "WHERE key = 'nobody'").is_empty());
    }
    #[test] fn where_key_like_prefix() {
        let dir = kv(&[("a_b1", b""), ("axb1", b""), ("user:1", b""), ("user:2", b""), ("zed", b"")]);
        assert_eq!(keys(dir.path(), "WHERE key LIKE 'user:%'"), ["user:1", "user:2"]);
        assert_eq!(keys(dir.path(), "WHERE key LIKE 'a_b%'"), ["a_b1"]);
        assert_eq!(keys(dir.path(), "WHERE key LIKE '%'").len(), 5);
    }
    #[test] fn projections_case_quotes_and_semicolon() {
        let dir = root(&[("ext-kv.v1.wal", put("a/\"b\" 名", "it's", b"v"))]);
        let result = run_query(dir.path(), "select value,\n KEY\nfrom \"ext-kv.v1/a/\"\"b\"\" 名\" where key = 'it''s' limit 5 ;", None).unwrap();
        assert_eq!(result.columns, ["value", "key"]);
        assert_eq!(serde_json::json!(result.rows), serde_json::json!([["v", "it's"]]));
    }
    #[test] fn limit_and_row_cap_semantics() {
        let dir = kv(&[("1", b""), ("2", b""), ("3", b""), ("4", b""), ("5", b"")]);
        let run = |tail: &str, cap| { let r = run_query(dir.path(), &format!("SELECT * FROM \"kv/app\" {tail}"), Some(cap)).unwrap(); (r.rows.len(), r.truncated) };
        assert_eq!(run("", 0), (1, true));
        assert_eq!(run("", 2), (2, true));
        assert_eq!(run("", 5), (5, false));
        assert_eq!(run("", 5000), (5, false));
        assert_eq!(run("LIMIT 1", 5000), (1, false));
        assert_eq!(run("LIMIT 0", 5000), (0, false));
        assert_eq!(run("LIMIT 2", 2), (2, false));
        assert_eq!(run("LIMIT 4", 2), (2, true));
        let many: Vec<u8> = (0..1001).flat_map(|i| put("app", &format!("{i:04}"), b"")).collect();
        let dir = root(&[("kv.wal", many)]);
        let count = |cap| { let r = run_query(dir.path(), "SELECT key FROM \"kv/app\"", cap).unwrap(); (r.rows.len(), r.truncated) };
        assert_eq!(count(Some(5000)), (1000, true));
        assert_eq!(count(None), (200, true));
    }
    #[test] fn torn_tail_is_rejected() {
        let whole = put("app", "k", b"value");
        for cut in [whole.len() - 1, 11, 5] { assert_corrupt([whole.clone(), whole[..cut].to_vec()].concat(), "truncated"); }
    }
    #[test] fn crc_mismatch_is_rejected() {
        let mut bytes = put("app", "k", b"value");
        bytes[20] ^= 1;
        assert_corrupt(bytes, "checksum mismatch");
    }
    #[test] fn bad_magic_is_rejected() {
        let mut bytes = put("app", "k", b"value");
        bytes[..4].copy_from_slice(b"XXXX");
        assert_corrupt(bytes, "invalid WAL magic");
    }
    #[test] fn oversized_declared_length_is_rejected() {
        let declare = |length: usize| [&MAGIC[..], &(length as u32).to_le_bytes(), &[0; 4]].concat();
        assert_corrupt(declare(MAX_PAYLOAD + 1), "oversized");
        assert_corrupt(declare(MAX_PAYLOAD), "truncated");
        let largest = record(1, b"n", b"k", &vec![b'x'; MAX_PAYLOAD - RECORD_HEADER - 2]);
        assert_eq!(largest.len(), MAX_PAYLOAD);
        assert_eq!(replay(&frame(&largest)).unwrap().len(), 1);
    }
    #[test] fn malformed_records_are_rejected() {
        let mut inconsistent = record(1, b"n", b"k", b"v");
        inconsistent[7] = 9;
        for (payload, reason) in [
            (vec![1; 10], "too short"),
            (inconsistent, "length mismatch"),
            (record(1, &[0xff], b"k", b"v"), "namespace is not UTF-8"),
            (record(1, b"n", &[0xff], b"v"), "key is not UTF-8"),
            (record(1, b"", b"k", b"v"), "empty namespace or key"),
            (record(1, b"n", b"", b"v"), "empty namespace or key"),
            (record(3, b"n", b"k", b""), "unknown operation"),
            (record(2, b"n", b"k", b"v"), "delete carries a value"),
        ] { assert_corrupt(frame(&payload), reason); }
    }
    #[test] fn oversized_file_is_rejected() {
        let bytes = put("app", "k", b"v");
        let size = bytes.len() as u64;
        let dir = root(&[("kv.wal", bytes)]);
        let path = dir.path().join("kv.wal");
        assert!(load(&path, size).is_ok());
        assert!(database_error(load(&path, size - 1)).contains(&format!("{} byte limit", size - 1)));
    }
    #[test] fn rejects_unsupported_statements() {
        let dir = kv(&[("k", b"v")]);
        for sql in [
            "", "   ", "DELETE FROM \"kv/app\"", "INSERT INTO \"kv/app\" VALUES ('a','b')", "DROP TABLE \"kv/app\"",
            "SELECT * FROM \"kv/app\"; SELECT * FROM \"kv/app\"", "SELECT * FROM \"kv/app\";;",
            "SELECT * FROM \"kv/app\" JOIN \"kv/app\"", "SELECT * FROM \"kv/app\" ORDER BY key", "SELECT * FROM \"kv/app\" GROUP BY key",
            "SELECT * FROM kv", "SELECT * FROM", "SELECT , FROM \"kv/app\"", "SELECT * FROM \"kv/app\" @", "SELECT * FROM \"kv/app",
            "SELECT * FROM \"kv/app\" WHERE key = 'k", "SELECT * FROM \"kv/app\" WHERE key = k", "SELECT * FROM \"kv/app\" WHERE value = 'v'",
            "SELECT * FROM \"kv/app\" WHERE key > 'k'", "SELECT * FROM \"kv/app\" LIMIT abc", "SELECT * FROM \"kv/app\" LIMIT -1", "SELECT * FROM \"kv/app\" LIMIT",
            "SELECT * FROM \"kv/app\" LIMIT 99999999999999999999999", "SELECT * FROM \"kv/app\" WHERE key LIKE 'k'", "SELECT * FROM \"kv/app\" WHERE key LIKE 'a%b%'",
        ] {
            let message = unsupported_error(run_query(dir.path(), sql, None));
            assert!(message.contains(GRAMMAR), "{sql}: {message}");
        }
    }
    #[test] fn unknown_table_and_column_errors() {
        let dir = kv(&[("k", b"v")]);
        for table in ["kv/missing", "nope/app", "users"] {
            let message = unsupported_error(run_query(dir.path(), &format!("SELECT * FROM \"{table}\""), None));
            assert!(message.contains(table) && message.contains("\"kv/app\""), "{message}");
        }
        assert!(unsupported_error(run_query(dir.path(), "SELECT name FROM \"kv/app\"", None)).contains("key and value"));
        assert!(unsupported_error(run_query(root(&[]).path(), "SELECT * FROM \"kv/app\"", None)).contains("none"));
    }
    #[test] fn read_only_has_no_side_effects() {
        let dir = kv(&[("k", b"v")]);
        let path = dir.path().join("kv.wal");
        let snapshot = || (fs::read(&path).unwrap(), fs::metadata(&path).unwrap().modified().unwrap(), fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>());
        let before = snapshot();
        inspect(dir.path()).unwrap();
        keys(dir.path(), "");
        unsupported_error(run_query(dir.path(), "SELECT * FROM \"new/app\"", None));
        unsupported_error(run_query(dir.path(), "DELETE FROM \"kv/app\"", None));
        assert_eq!(snapshot(), before);
    }
    #[test] fn each_request_rereads_the_log() {
        let dir = kv(&[("a", b"1")]);
        assert_eq!(keys(dir.path(), ""), ["a"]);
        fs::OpenOptions::new().append(true).open(dir.path().join("kv.wal")).unwrap().write_all(&put("app", "b", b"2")).unwrap();
        assert_eq!(keys(dir.path(), ""), ["a", "b"]);
    }
    #[test] fn missing_root_errors_without_creating_anything() {
        let dir = root(&[]);
        let missing = dir.path().join("missing");
        for path in [missing.clone(), missing.join("kv.wal")] {
            database_error(inspect(&path).map(|_| ()));
            database_error(run_query(&path, "SELECT * FROM \"kv/app\"", None).map(|_| ()));
        }
        assert!(!missing.exists());
    }
    #[test] fn root_label_falls_back_to_the_path() {
        assert_eq!(root_label(Path::new("some/data")), "data");
        assert_eq!(root_label(Path::new("/")), "/");
    }
}
