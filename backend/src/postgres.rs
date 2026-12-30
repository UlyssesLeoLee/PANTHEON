//! PostgreSQL backend. Every request uses its own read-only transaction on a local connection.
use crate::{quoted, tables::{browse_sql, no_such_table, references, BrowsePage, BrowseRequest, Details, DetailsRequest, Dialect, IndexInfo}, ApiError, Column, ForeignKey, QueryResponse, Schema, TableInfo};
use postgres::{config::Host, types::{to_sql_checked, Format, IsNull, ToSql, Type}, Client, Config, NoTls, Transaction};
use serde_json::{Map, Value};
use std::{error::Error, fmt, time::Duration};

/// A checked connection string. `Debug` hides it because it can contain a password.
#[derive(Clone)]
pub struct Target(Box<Config>);

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "Target({})", self.database()) }
}

impl Target {
    pub fn is_url(text: &str) -> bool { text.starts_with("postgres://") || text.starts_with("postgresql://") }

    /// Accepts local servers only: the connection is not encrypted.
    pub fn parse(url: &str, password: Option<String>) -> Result<Self, String> {
        // The parser's own message could repeat parts of the URL.
        let mut config: Config = url.parse().map_err(|_| "PANTHEON_DB_PATH is not a valid PostgreSQL URL".to_string())?;
        let local = |host: &Host| match host { Host::Tcp(name) => ["localhost", "127.0.0.1", "::1"].contains(&name.as_str()), #[cfg(unix)] Host::Unix(_) => true };
        if config.get_hosts().is_empty() || !config.get_hosts().iter().all(local) || !config.get_hostaddrs().iter().all(|a| a.is_loopback()) {
            return Err("PostgreSQL must be on localhost, because the connection is not encrypted; use an SSH tunnel for other servers".into());
        }
        if config.get_password().is_none() { if let Some(password) = password { config.password(password); } }
        config.connect_timeout(Duration::from_secs(5)).application_name("PANTHEON");
        Ok(Self(Box::new(config)))
    }

    fn database(&self) -> &str { self.0.get_dbname().or(self.0.get_user()).unwrap_or("postgres") }

    fn read<T>(&self, job: impl FnOnce(&mut Transaction<'_>) -> Result<T, ApiError>) -> Result<T, ApiError> {
        let mut client: Client = self.0.connect(NoTls)?;
        let mut tx = client.build_transaction().read_only(true).start()?;
        tx.batch_execute("SET LOCAL statement_timeout = '5s'")?;
        job(&mut tx)
    }
}

impl From<postgres::Error> for ApiError {
    fn from(e: postgres::Error) -> Self {
        Self::Database(match e.as_db_error() {
            Some(db) => [Some(db.message()), db.detail(), db.hint()].into_iter().flatten().collect::<Vec<_>>().join(" · "),
            None => e.source().map_or_else(|| e.to_string(), |cause| format!("{e}: {cause}")),
        })
    }
}

/// A bind value sent as text, so that the server converts it to the type it expects.
#[derive(Debug)]
struct Text(Option<String>);

impl Text {
    fn new(value: &Value) -> Result<Self, ApiError> {
        Ok(Self(match value {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            Value::Bool(_) | Value::Number(_) => Some(value.to_string()),
            Value::Array(_) | Value::Object(_) => return Err(ApiError::Unsupported("Values must be text, numbers, booleans or null".into())),
        }))
    }
}

impl ToSql for Text {
    fn to_sql(&self, _: &Type, out: &mut bytes::BytesMut) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        Ok(match &self.0 { Some(text) => { out.extend_from_slice(text.as_bytes()); IsNull::No } None => IsNull::Yes })
    }
    fn accepts(_: &Type) -> bool { true }
    fn encode_format(&self, _: &Type) -> Format { Format::Text }
    to_sql_checked!();
}

/// Rewrites `:name` parameters to `$n` outside quotes, comments and `::` casts.
fn positional(sql: &str) -> (String, Vec<String>) {
    let chars: Vec<char> = sql.chars().collect();
    let (mut out, mut names, mut i) = (String::new(), Vec::<String>::new(), 0);
    let is_word = |c: &char| c.is_alphanumeric() || *c == '_';
    while i < chars.len() {
        let next = chars.get(i + 1);
        let end = match chars[i] {
            q @ ('\'' | '"') => chars[i + 1..].iter().position(|c| *c == q).map(|n| i + n + 2),
            '-' if next == Some(&'-') => chars[i..].iter().position(|c| *c == '\n').map(|n| i + n),
            '/' if next == Some(&'*') => chars[i + 2..].windows(2).position(|w| w == ['*', '/']).map(|n| i + n + 4),
            ':' if next == Some(&':') => Some(i + 2),
            ':' if next.is_some_and(|c| c.is_alphabetic() || *c == '_') => {
                let name: String = chars[i + 1..].iter().take_while(|c| is_word(c)).collect();
                i += 1 + name.chars().count();
                let at = names.iter().position(|n| *n == name).unwrap_or_else(|| { names.push(name); names.len() - 1 });
                out.push_str(&format!("${}", at + 1));
                continue;
            }
            _ => Some(i + 1),
        }.unwrap_or(chars.len());
        out.extend(&chars[i..end]);
        i = end;
    }
    (out, names)
}

fn cell(kind: &Type, text: Option<String>) -> Value {
    let Some(text) = text else { return Value::Null };
    match *kind {
        Type::BOOL => Value::Bool(text == "true"),
        Type::INT2 | Type::INT4 | Type::INT8 | Type::OID => text.parse().map(crate::integer).unwrap_or(Value::String(text)),
        Type::FLOAT4 | Type::FLOAT8 => text.parse().ok().and_then(serde_json::Number::from_f64).map_or(Value::String(text), Value::Number),
        Type::BYTEA => Value::String(format!("[BLOB {} bytes]", text.len().saturating_sub(2) / 2)),
        _ => Value::String(text),
    }
}

/// Runs one query and returns at most `cap` rows. All values are read in their text form.
fn fetch(tx: &mut Transaction<'_>, sql: &str, values: &[Text], cap: usize, explain: bool) -> Result<QueryResponse, ApiError> {
    let statement = tx.prepare(sql)?;
    if statement.params().len() != values.len() { return Err(ApiError::Unsupported("Use :name for query parameters".into())); }
    let kinds: Vec<Type> = statement.columns().iter().map(|c| c.type_().clone()).collect();
    let columns: Vec<String> = statement.columns().iter().map(|c| c.name().to_string()).collect();
    if columns.is_empty() { return Err(ApiError::ForbiddenSql); }
    let binds: Vec<&(dyn ToSql + Sync)> = values.iter().map(|v| v as &(dyn ToSql + Sync)).collect();
    let rows = if explain { tx.query(&statement, &binds)? } else {
        let names: Vec<String> = (0..columns.len()).map(|i| format!("c{i}")).collect();
        let casts: Vec<String> = names.iter().map(|n| format!("{n}::text")).collect();
        let body = sql.trim_end().trim_end_matches(';');
        tx.query(&format!("SELECT {} FROM ({body}\n) AS q({}) LIMIT {}", casts.join(", "), names.join(", "), cap + 1), &binds)?
    };
    let truncated = rows.len() > cap;
    let rows = rows.iter().take(cap).map(|r| kinds.iter().enumerate().map(|(i, k)| r.try_get(i).map(|text| cell(k, text))).collect()).collect::<Result<Vec<Vec<_>>, _>>()?;
    Ok(QueryResponse { columns, rows, truncated })
}

pub fn run_query(target: &Target, sql: &str, params: &Map<String, Value>, limit: Option<usize>) -> Result<QueryResponse, ApiError> {
    let verb = crate::check_statement(sql)?;
    let (sql, names) = positional(sql.trim());
    let values = names.iter().map(|n| Text::new(params.get(n).ok_or_else(|| ApiError::Unsupported(format!("Missing value for parameter :{n}")))?)).collect::<Result<Vec<_>, _>>()?;
    target.read(|tx| fetch(tx, &sql, &values, limit.unwrap_or(200).clamp(1, 1000), verb == "EXPLAIN"))
}

const RELATIONS: &str = "FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
  WHERE c.relkind IN ('r','p','v','m','f') AND n.nspname <> 'information_schema' AND n.nspname !~ '^pg_'";

/// The name shown to the user: tables outside `public` carry their schema.
fn display(schema: &str, table: &str) -> String { if schema == "public" { table.into() } else { format!("{schema}.{table}") } }

struct Relation { oid: u32, info: TableInfo, defaults: Vec<Option<String>> }

fn relations(tx: &mut Transaction<'_>) -> Result<Vec<Relation>, ApiError> {
    let mut found: Vec<Relation> = tx.query(&format!("SELECT c.oid, n.nspname::text, c.relname::text, c.relkind IN ('v','m') {RELATIONS} ORDER BY n.nspname <> 'public', n.nspname, c.relname"), &[])?.iter().map(|r| {
        let (schema, table): (String, String) = (r.get(1), r.get(2));
        Relation { oid: r.get(0), defaults: vec![], info: TableInfo { name: display(&schema, &table), columns: vec![], foreign_keys: vec![], view: r.get(3), sql_name: Some(format!("{}.{}", quoted(&schema), quoted(&table))) } }
    }).collect();
    let columns = tx.query(&format!("SELECT a.attrelid, a.attname::text, format_type(a.atttypid, a.atttypmod), a.attnotnull,
        EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = a.attrelid AND i.indisprimary AND a.attnum = ANY(i.indkey)), pg_get_expr(d.adbin, d.adrelid)
        FROM pg_attribute a LEFT JOIN pg_attrdef d ON d.adrelid = a.attrelid AND d.adnum = a.attnum
        WHERE a.attnum > 0 AND NOT a.attisdropped AND a.attrelid IN (SELECT c.oid {RELATIONS}) ORDER BY a.attrelid, a.attnum"), &[])?;
    for r in &columns {
        let Some(relation) = found.iter_mut().find(|t| t.oid == r.get::<_, u32>(0)) else { continue };
        relation.info.columns.push(Column { name: r.get(1), data_type: r.get(2), not_null: r.get(3), primary_key: r.get(4) });
        relation.defaults.push(r.get(5));
    }
    let keys = tx.query("SELECT k.conrelid, f.attname::text, n.nspname::text, c.relname::text, t.attname::text, k.oid
        FROM pg_constraint k CROSS JOIN LATERAL unnest(k.conkey, k.confkey) WITH ORDINALITY AS p(a, b, i)
        JOIN pg_attribute f ON f.attrelid = k.conrelid AND f.attnum = p.a JOIN pg_attribute t ON t.attrelid = k.confrelid AND t.attnum = p.b
        JOIN pg_class c ON c.oid = k.confrelid JOIN pg_namespace n ON n.oid = c.relnamespace
        WHERE k.contype = 'f' ORDER BY k.conname, p.i", &[])?;
    for r in &keys {
        let Some(relation) = found.iter_mut().find(|t| t.oid == r.get::<_, u32>(0)) else { continue };
        relation.info.foreign_keys.push(ForeignKey { from: r.get(1), to_table: display(r.get(2), r.get(3)), to: r.get(4), group: r.get::<_, u32>(5).into() });
    }
    Ok(found)
}

pub fn inspect(target: &Target) -> Result<Schema, ApiError> {
    let tables = target.read(relations)?.into_iter().map(|r| r.info).collect();
    Ok(Schema { database: target.database().into(), tables })
}

pub fn details(target: &Target, request: &DetailsRequest) -> Result<Details, ApiError> {
    target.read(|tx| {
        let all = relations(tx)?;
        let Relation { oid, info, defaults } = all.iter().find(|t| t.info.name == request.table).ok_or_else(|| no_such_table(&request.table))?;
        let indexes = tx.query("SELECT c.relname::text, i.indisunique, ARRAY(SELECT pg_get_indexdef(i.indexrelid, k, true) FROM generate_series(1, i.indnkeyatts) k)
            FROM pg_index i JOIN pg_class c ON c.oid = i.indexrelid WHERE i.indrelid = $1 ORDER BY c.relname", &[oid])?
            .iter().map(|r| IndexInfo { name: r.get(0), unique: r.get(1), columns: r.get(2) }).collect();
        let ddl = if info.view { let body: String = tx.query_one("SELECT pg_get_viewdef($1::oid, true)", &[oid])?.get(0); Some(format!("CREATE VIEW {} AS\n{body}", info.sql_name.as_deref().unwrap_or_default())) } else { None };
        let tables: Vec<TableInfo> = all.iter().map(|t| t.info.clone()).collect();
        Ok(Details { name: info.name.clone(), columns: info.columns.clone(), defaults: defaults.clone(), indexes, foreign_keys: info.foreign_keys.clone(), referenced_by: references(&tables, &info.name), ddl })
    })
}

pub fn browse(target: &Target, request: &BrowseRequest) -> Result<BrowsePage, ApiError> {
    target.read(|tx| {
        let all = relations(tx)?;
        let info = &all.iter().find(|t| t.info.name == request.table).ok_or_else(|| no_such_table(&request.table))?.info;
        let sql = browse_sql(info.sql_name.as_deref().unwrap_or_default(), &info.columns, request, Dialect::Postgres)?;
        let values = sql.values.iter().map(Text::new).collect::<Result<Vec<_>, _>>()?;
        let result = fetch(tx, &sql.rows, &values, sql.limit, false)?;
        let binds: Vec<&(dyn ToSql + Sync)> = values.iter().map(|v| v as &(dyn ToSql + Sync)).collect();
        let total = tx.query_one(&sql.count, &binds).ok().map(|r| r.get(0));
        Ok(BrowsePage { result, total })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn targets_must_be_local_and_never_print_passwords() {
        assert!(Target::is_url("postgresql://x") && !Target::is_url("C:/data/x.db"));
        let target = Target::parse("postgres://me:hunter2@localhost/shop", None).unwrap();
        assert_eq!(format!("{target:?}"), "Target(shop)");
        assert_eq!(Target::parse("postgres://me@127.0.0.1", Some("p".into())).unwrap().0.get_password(), Some(&b"p"[..]));
        for url in ["postgres://me@db.example.com/x", "postgres:///x", "postgres://localhost,evil.example/x", "postgres://localhost/x?hostaddr=10.0.0.1"] {
            assert!(Target::parse(url, None).unwrap_err().contains("localhost"), "{url}");
        }
        assert!(!Target::parse("postgres://me:hunter2@localhost:port/x", None).unwrap_err().contains("hunter2"));
    }

    #[test]
    fn named_parameters_become_positions() {
        let (sql, names) = positional("SELECT ':a', \":b\", x::int, :id /* :c */ -- :d\n, :name, :id");
        assert_eq!(sql, "SELECT ':a', \":b\", x::int, $1 /* :c */ -- :d\n, $2, $1");
        assert_eq!(names, ["id", "name"]);
        assert_eq!(positional("SELECT 'open :a").1.len(), 0);
    }

    #[test]
    fn cells_keep_their_type() {
        assert_eq!(cell(&Type::INT8, Some("9007199254740993".into())), json!("9007199254740993"));
        assert_eq!(cell(&Type::INT4, Some("7".into())), json!(7));
        assert_eq!(cell(&Type::FLOAT8, Some("NaN".into())), json!("NaN"));
        assert_eq!(cell(&Type::BOOL, Some("true".into())), json!(true));
        assert_eq!(cell(&Type::BYTEA, Some("\\x0102".into())), json!("[BLOB 2 bytes]"));
        assert_eq!(cell(&Type::NUMERIC, Some("1.10".into())), json!("1.10"));
        assert_eq!(cell(&Type::TEXT, None), Value::Null);
    }

    /// Needs `PANTHEON_TEST_PG_URL`, a database this test may write to. Skipped without it.
    #[test]
    fn reads_a_real_server() {
        let Ok(url) = std::env::var("PANTHEON_TEST_PG_URL") else { eprintln!("skipped: PANTHEON_TEST_PG_URL is not set"); return };
        let target = Target::parse(&url, None).unwrap();
        target.0.connect(NoTls).unwrap().batch_execute(
            "DROP SCHEMA IF EXISTS pantheon_test CASCADE; CREATE SCHEMA pantheon_test; SET search_path = pantheon_test;
             CREATE TABLE users(id bigint PRIMARY KEY, name varchar(20) NOT NULL DEFAULT 'x', price numeric(8,2), seen timestamptz, tags jsonb, raw bytea);
             CREATE TABLE \"Odd Name\"(a int, b int, PRIMARY KEY(a, b), owner bigint REFERENCES users(id));
             CREATE TABLE child(a int, b int, FOREIGN KEY(a, b) REFERENCES \"Odd Name\"(a, b)); CREATE INDEX child_expr ON child(b, (a + 1));
             CREATE VIEW cheap AS SELECT id FROM users;
             INSERT INTO users VALUES(1,'Ada',1.10,NULL,'{\"a\":1}','\\x01'),(9007199254740993,'bob',NULL,'2026-01-02Z',NULL,NULL);",
        ).unwrap();
        let none = Map::new();
        let schema = inspect(&target).unwrap();
        let table = |name: &str| schema.tables.iter().find(|t| t.name == format!("pantheon_test.{name}")).unwrap();
        assert_eq!(table("users").columns[1].data_type, "character varying(20)");
        assert!(table("users").columns[0].primary_key && table("cheap").view);
        assert_eq!(table("Odd Name").sql_name.as_deref(), Some("\"pantheon_test\".\"Odd Name\""));
        let keys = &table("child").foreign_keys;
        assert_eq!((keys[0].to.as_str(), keys[1].to.as_str(), keys[0].group == keys[1].group), ("a", "b", true));

        let result = run_query(&target, "SELECT u.*, u.id FROM pantheon_test.users u ORDER BY name; ", &none, Some(1)).unwrap();
        assert_eq!((result.columns.len(), result.truncated), (7, true));
        assert_eq!(result.rows[0][..3], [json!(1), json!("Ada"), json!("1.10")]);
        assert_eq!(result.rows[0][5], json!("[BLOB 1 bytes]"));
        let params = json!({"id":1,"name":"x' OR true --"});
        let rows = |sql: &str| run_query(&target, sql, params.as_object().unwrap(), None).map(|r| r.rows);
        assert_eq!(rows("SELECT name FROM pantheon_test.users WHERE id = :id").unwrap(), [[json!("Ada")]]);
        assert!(rows("SELECT name FROM pantheon_test.users WHERE name = :name").unwrap().is_empty());
        assert!(rows("SELECT :missing::int").unwrap_err().to_string().contains(":missing"));
        assert!(rows("SELECT $1::int").is_err());
        assert!(run_query(&target, "EXPLAIN SELECT 1", &none, None).unwrap().rows[0][0].as_str().unwrap().contains("Result"));
        for sql in ["WITH d AS (DELETE FROM pantheon_test.users RETURNING *) SELECT * FROM d", "SELECT set_config('transaction_read_only','off',true), nextval('x')", "EXPLAIN ANALYZE DELETE FROM pantheon_test.child", "DELETE FROM pantheon_test.users", "SELECT 1; SELECT 2", "SELECT nope"] {
            assert!(run_query(&target, sql, &none, None).is_err(), "{sql}");
        }

        let details = |name: &str| super::details(&target, &DetailsRequest { table: name.into() });
        let users = details("pantheon_test.users").unwrap();
        assert_eq!(users.defaults[1].as_deref(), Some("'x'::character varying"));
        assert_eq!((users.indexes[0].unique, users.referenced_by[0].table.as_str()), (true, "pantheon_test.Odd Name"));
        assert_eq!(details("pantheon_test.child").unwrap().indexes[0].columns, ["b", "(a + 1)"]);
        assert!(details("pantheon_test.cheap").unwrap().ddl.unwrap().starts_with("CREATE VIEW"));
        assert!(details("none").is_err());

        let browse = |request: Value| super::browse(&target, &serde_json::from_value(request).unwrap());
        let page = browse(json!({"table":"pantheon_test.users","filters":[{"column":"name","op":"contains","value":"BO"},{"column":"id","op":">","value":"5"}],"sort":{"column":"seen","desc":true}})).unwrap();
        assert_eq!((page.total, page.result.rows[0][0].clone()), (Some(1), json!("9007199254740993")));
        assert!(browse(json!({"table":"none"})).is_err());
        assert!(browse(json!({"table":"pantheon_test.users","filters":[{"column":"id","op":"=","value":[1]}]})).is_err());
    }
}
