//! PITHOS-native, read-only tools: store health, key browsing, version history, time travel and the log.
//!
//! A point in time is a WAL byte offset, with the same meaning as `polydb-backup replay --to-offset`:
//! a frame counts only when it ends at or before the offset.

use crate::{pithos::{self, Damage, Record}, ApiError};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, VecDeque}, fmt::Write, ops::Bound, path::Path, time::UNIX_EPOCH};

const PREVIEW_CHARS: usize = 160;
const MAX_TEXT_BYTES: usize = 256 * 1024;
const MAX_HEX_BYTES: usize = 4 * 1024;
const MAX_VERSIONS: usize = 200;

#[derive(Debug, Serialize)]
pub struct Overview { pub root: String, pub stores: Vec<StoreInfo> }
#[derive(Debug, Serialize)]
pub struct StoreInfo {
    pub name: String, pub model: &'static str, pub path: String, pub file_bytes: usize, pub modified_ms: Option<u64>,
    pub damage: Option<Damage>, pub intact_bytes: usize, pub records: usize, pub puts: usize, pub deletes: usize,
    pub live_keys: usize, pub live_bytes: usize, pub reclaimable_bytes: usize, pub namespaces: Vec<NamespaceInfo>,
}
#[derive(Debug, Serialize)]
pub struct NamespaceInfo { pub name: String, pub keys: usize, pub live_bytes: usize }

#[derive(Debug, Deserialize)]
pub struct EntriesRequest {
    pub store: String, pub namespace: String, #[serde(default)] pub prefix: String,
    pub after: Option<String>, pub limit: Option<usize>, pub at: Option<usize>,
}
#[derive(Debug, Serialize)]
pub struct EntriesPage { pub entries: Vec<EntrySummary>, pub next: Option<String>, pub total: usize }
#[derive(Debug, Serialize)]
pub struct EntrySummary { pub key: String, pub offset: usize, #[serde(flatten)] pub value: Summary }
/// Size, detected format and a short preview of a value.
#[derive(Debug, PartialEq, Serialize)]
pub struct Summary { pub bytes: usize, pub format: &'static str, pub preview: String }

#[derive(Debug, Deserialize)]
pub struct EntryRequest { pub store: String, pub namespace: String, pub key: String, pub at: Option<usize> }
#[derive(Debug, Serialize)]
pub struct EntryDetail { pub value: Option<ValueDetail>, pub versions: Vec<LogRecord>, pub version_count: usize }
#[derive(Debug, Serialize)]
pub struct ValueDetail { pub bytes: usize, pub format: &'static str, pub text: Option<String>, pub hex: String, pub clipped: bool }

#[derive(Debug, Deserialize)]
pub struct LogRequest { pub store: String, pub before: Option<usize>, pub limit: Option<usize> }
#[derive(Debug, Serialize)]
pub struct LogPage { pub records: Vec<LogRecord>, pub next: Option<usize>, pub damage: Option<Damage> }
#[derive(Debug, Serialize)]
pub struct LogRecord { pub offset: usize, pub end: usize, pub op: &'static str, pub namespace: String, pub key: String, pub value: Option<Summary> }

/// Reports every store, including damaged ones, with statistics for the intact part of its log.
pub fn overview(root: &Path) -> Result<Overview, ApiError> {
    let stores = pithos::discover(root)?.into_iter().map(|store| {
        let bytes = pithos::read_file(&store.path, pithos::MAX_WAL_BYTES)?;
        let modified_ms = std::fs::metadata(&store.path).and_then(|m| m.modified()).ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok()).map(|age| age.as_millis() as u64);
        let mut info = StoreInfo {
            model: match store.name.as_str() { "kv" => "kv", "document" => "document", _ => "unknown" },
            name: store.name, path: display_path(&store.path), file_bytes: bytes.len(), modified_ms,
            damage: None, intact_bytes: 0, records: 0, puts: 0, deletes: 0, live_keys: 0, live_bytes: 0, reclaimable_bytes: 0, namespaces: Vec::new(),
        };
        let mut live: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
        for record in pithos::records(&bytes) {
            let record = match record { Ok(record) => record, Err(damage) => { info.damage = Some(damage); break; } };
            info.intact_bytes = record.end;
            info.records += 1;
            if record.delete {
                info.deletes += 1;
                if let Some(keys) = live.get_mut(record.namespace) { keys.remove(record.key); }
            } else {
                info.puts += 1;
                live.entry(record.namespace).or_default().insert(record.key, record.end - record.offset);
            }
        }
        info.namespaces = live.into_iter().filter(|(_, keys)| !keys.is_empty())
            .map(|(name, keys)| NamespaceInfo { name: name.into(), keys: keys.len(), live_bytes: keys.values().sum() }).collect();
        info.live_keys = info.namespaces.iter().map(|namespace| namespace.keys).sum();
        info.live_bytes = info.namespaces.iter().map(|namespace| namespace.live_bytes).sum();
        info.reclaimable_bytes = info.intact_bytes - info.live_bytes;
        Ok(info)
    }).collect::<Result<_, ApiError>>()?;
    Ok(Overview { root: display_path(root), stores })
}

/// Lists the keys of one namespace in order, one page at a time.
pub fn entries(root: &Path, request: &EntriesRequest) -> Result<EntriesPage, ApiError> {
    let (path, bytes) = open(root, &request.store)?;
    let mut live = BTreeMap::new();
    visit_until(&path, &bytes, request.at, |record| {
        if record.namespace != request.namespace || !record.key.starts_with(&request.prefix) { return; }
        if record.delete { live.remove(record.key); } else { live.insert(record.key, record); }
    })?;
    let limit = request.limit.unwrap_or(100).clamp(1, 500);
    let start = request.after.as_deref().map_or(Bound::Unbounded, Bound::Excluded);
    let mut rest = live.range::<str, _>((start, Bound::Unbounded));
    let entries: Vec<_> = rest.by_ref().take(limit)
        .map(|(key, record)| EntrySummary { key: key.to_string(), offset: record.offset, value: summarize(record.value) }).collect();
    let next = if rest.next().is_some() { entries.last().map(|entry| entry.key.clone()) } else { None };
    Ok(EntriesPage { entries, next, total: live.len() })
}

/// Returns one value and every recorded version of its key.
pub fn entry(root: &Path, request: &EntryRequest) -> Result<EntryDetail, ApiError> {
    let (path, bytes) = open(root, &request.store)?;
    let ours = |record: &Record<'_>| record.namespace == request.namespace && record.key == request.key;
    let mut value = None;
    visit_until(&path, &bytes, request.at, |record| {
        if ours(&record) { value = (!record.delete).then_some(record.value); }
    })?;
    // Versions after `at` stay visible so the caller can move forward again.
    let mut version_count = 0;
    let mut newest = VecDeque::new();
    for record in pithos::records(&bytes).map_while(Result::ok).filter(ours) {
        version_count += 1;
        keep_newest(&mut newest, record, MAX_VERSIONS);
    }
    Ok(EntryDetail { value: value.map(describe), versions: newest.into_iter().rev().map(log_record).collect(), version_count })
}

/// Pages backwards through the operations of one store.
pub fn log(root: &Path, request: &LogRequest) -> Result<LogPage, ApiError> {
    let (_, bytes) = open(root, &request.store)?;
    let limit = request.limit.unwrap_or(100).clamp(1, 500);
    let before = request.before.unwrap_or(usize::MAX);
    let mut damage = None;
    let mut newest = VecDeque::new();
    for record in pithos::records(&bytes) {
        match record {
            Ok(record) if record.offset < before => keep_newest(&mut newest, record, limit),
            Ok(_) => {}
            Err(found) => damage = Some(found),
        }
    }
    let next = newest.front().map(|record: &Record<'_>| record.offset).filter(|offset| *offset > 0);
    Ok(LogPage { records: newest.into_iter().rev().map(log_record).collect(), next, damage })
}

fn open(root: &Path, name: &str) -> Result<(std::path::PathBuf, Vec<u8>), ApiError> {
    let stores = pithos::discover(root)?;
    let Some(store) = stores.iter().find(|store| store.name == name) else {
        let names = stores.iter().map(|store| store.name.as_str()).collect::<Vec<_>>().join(", ");
        return Err(ApiError::Unsupported(format!("Unknown PITHOS store {name:?}. Available stores: {}", if names.is_empty() { "none" } else { &names })));
    };
    Ok((store.path.clone(), pithos::read_file(&store.path, pithos::MAX_WAL_BYTES)?))
}

/// Visits the records that make up the state at `at`; damage before that point is an error.
fn visit_until<'a>(path: &Path, bytes: &'a [u8], at: Option<usize>, mut visit: impl FnMut(Record<'a>)) -> Result<(), ApiError> {
    let at = at.unwrap_or(bytes.len());
    if at > bytes.len() { return Err(ApiError::Unsupported(format!("Offset {at} is past the end of the log ({} bytes)", bytes.len()))); }
    for record in pithos::records(bytes) {
        match record {
            Ok(record) if record.end <= at => visit(record),
            Err(damage) if damage.offset < at => return Err(pithos::file_error(path, damage)),
            _ => break,
        }
    }
    Ok(())
}

fn keep_newest<T>(queue: &mut VecDeque<T>, item: T, limit: usize) {
    if queue.len() == limit { queue.pop_front(); }
    queue.push_back(item);
}

fn log_record(record: Record<'_>) -> LogRecord {
    LogRecord {
        offset: record.offset, end: record.end, op: if record.delete { "delete" } else { "put" },
        namespace: record.namespace.into(), key: record.key.into(), value: (!record.delete).then(|| summarize(record.value)),
    }
}

fn classify(value: &[u8]) -> (&'static str, Option<&str>) {
    match std::str::from_utf8(value) {
        Ok(text) if text.trim_start().starts_with(['{', '[']) && serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok() => ("json", Some(text)),
        Ok(text) => ("text", Some(text)),
        Err(_) => ("binary", None),
    }
}

fn summarize(value: &[u8]) -> Summary {
    let (format, text) = classify(value);
    let preview = text.map_or_else(|| hex(&value[..value.len().min(24)]), |text| text.chars().take(PREVIEW_CHARS).collect());
    Summary { bytes: value.len(), format, preview }
}

fn describe(value: &[u8]) -> ValueDetail {
    let (format, text) = classify(value);
    let shown = text.map(|text| &text[..text.floor_char_boundary(MAX_TEXT_BYTES)]);
    let clipped = shown.map_or(value.len() > MAX_HEX_BYTES, |shown| shown.len() < value.len());
    ValueDetail { bytes: value.len(), format, text: shown.map(str::to_string), hex: hex(&value[..value.len().min(MAX_HEX_BYTES)]), clipped }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, byte| { let _ = write!(out, "{byte:02x}"); out })
}

/// Drops the Windows verbatim prefix so that the path can be pasted into a shell.
fn display_path(path: &Path) -> String {
    let text = path.display().to_string();
    match text.strip_prefix(r"\\?\UNC\") { Some(rest) => format!(r"\\{rest}"), None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pithos::tests::{frame, record};

    fn put(namespace: &str, key: &str, value: &[u8]) -> Vec<u8> { frame(&record(1, namespace.as_bytes(), key.as_bytes(), value)) }
    fn del(namespace: &str, key: &str) -> Vec<u8> { frame(&record(2, namespace.as_bytes(), key.as_bytes(), b"")) }
    fn store(frames: &[Vec<u8>]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("kv.wal"), frames.concat()).unwrap();
        dir
    }
    fn page(dir: &tempfile::TempDir, prefix: &str, after: Option<&str>, limit: Option<usize>, at: Option<usize>) -> Result<EntriesPage, ApiError> {
        entries(dir.path(), &EntriesRequest { store: "kv".into(), namespace: "n".into(), prefix: prefix.into(), after: after.map(Into::into), limit, at })
    }
    fn state(dir: &tempfile::TempDir, at: Option<usize>) -> Vec<(String, String)> {
        page(dir, "", None, None, at).unwrap().entries.into_iter().map(|entry| (entry.key, entry.value.preview)).collect()
    }
    fn detail(dir: &tempfile::TempDir, key: &str, at: Option<usize>) -> Result<EntryDetail, ApiError> {
        entry(dir.path(), &EntryRequest { store: "kv".into(), namespace: "n".into(), key: key.into(), at })
    }
    fn log_page(dir: &tempfile::TempDir, before: Option<usize>, limit: usize) -> LogPage {
        log(dir.path(), &LogRequest { store: "kv".into(), before, limit: Some(limit) }).unwrap()
    }

    #[test] fn overview_counts_operations_and_space() {
        let frames = [put("n", "a", b"old"), put("n", "a", b"new!"), put("m", "x", b"1"), del("m", "x"), del("m", "never"), put("z", "b", b"")];
        let dir = store(&frames);
        std::fs::write(dir.path().join("other.wal"), b"").unwrap();
        let overview = overview(dir.path()).unwrap();
        let [kv, other] = &overview.stores[..] else { panic!("{overview:?}") };
        assert_eq!((kv.model, kv.records, kv.puts, kv.deletes, kv.live_keys), ("kv", 6, 4, 2, 2));
        assert_eq!(kv.live_bytes, frames[1].len() + frames[5].len());
        assert_eq!(kv.reclaimable_bytes, kv.file_bytes - kv.live_bytes);
        assert_eq!(kv.namespaces.iter().map(|n| (n.name.as_str(), n.keys)).collect::<Vec<_>>(), [("n", 1), ("z", 1)]);
        assert!(kv.damage.is_none() && kv.modified_ms.is_some() && kv.path.ends_with("kv.wal"));
        assert_eq!((other.model, other.records, other.file_bytes), ("unknown", 0, 0));
    }
    #[test] fn overview_reports_damage_without_hiding_stores() {
        let good = put("n", "a", b"1");
        let dir = store(&[good.clone(), good[..good.len() - 1].to_vec()]);
        std::fs::write(dir.path().join("document.wal"), &good).unwrap();
        let stores = overview(dir.path()).unwrap().stores;
        assert_eq!((stores[0].model, stores[0].damage), ("document", None));
        assert_eq!(stores[1].damage, Some(Damage { offset: good.len(), reason: "truncated WAL entry" }));
        assert_eq!((stores[1].records, stores[1].intact_bytes), (1, good.len()));
    }
    #[test] fn entries_page_through_a_prefix() {
        let dir = store(&["k3", "k1", "x", "k2", "k5", "k4"].map(|key| put("n", key, b"v")));
        let mut seen = Vec::new();
        let mut after = None;
        loop {
            let page = page(&dir, "k", after.as_deref(), Some(2), None).unwrap();
            assert_eq!(page.total, 5);
            seen.extend(page.entries.into_iter().map(|entry| entry.key));
            after = page.next;
            if after.is_none() { break; }
        }
        assert_eq!(seen, ["k1", "k2", "k3", "k4", "k5"]);
        assert_eq!(page(&dir, "", None, Some(0), None).unwrap().entries.len(), 1);
        assert_eq!(page(&dir, "", None, Some(5000), None).unwrap().entries.len(), 6);
        assert_eq!(page(&dir, "none", None, None, None).unwrap().total, 0);
    }
    #[test] fn time_travel_applies_frames_up_to_the_offset() {
        let frames = [put("n", "a", b"1"), put("n", "a", b"2"), del("n", "a"), put("n", "b", b"3")];
        let dir = store(&frames);
        let ends: Vec<usize> = frames.iter().scan(0, |end, frame| { *end += frame.len(); Some(*end) }).collect();
        let pair = |key: &str, value: &str| (key.to_string(), value.to_string());
        assert!(state(&dir, Some(0)).is_empty());
        assert_eq!(state(&dir, Some(ends[0])), [pair("a", "1")]);
        assert_eq!(state(&dir, Some(ends[1] - 1)), [pair("a", "1")]);
        assert_eq!(state(&dir, Some(ends[1])), [pair("a", "2")]);
        assert!(state(&dir, Some(ends[2])).is_empty());
        assert_eq!(state(&dir, Some(ends[3])), state(&dir, None));
        assert_eq!(state(&dir, None), [pair("b", "3")]);
    }
    #[test] fn entry_lists_versions_newest_first() {
        let first = put("n", "a", b"1");
        let dir = store(&[first.clone(), put("other", "a", b"no"), put("n", "a", b"2"), del("n", "a")]);
        let now = detail(&dir, "a", None).unwrap();
        assert!(now.value.is_none());
        assert_eq!(now.versions.iter().map(|v| v.op).collect::<Vec<_>>(), ["delete", "put", "put"]);
        assert!(now.versions[0].value.is_none());
        let then = detail(&dir, "a", Some(first.len())).unwrap();
        assert_eq!(then.value.unwrap().text.as_deref(), Some("1"));
        assert_eq!((then.version_count, then.versions[2].end), (3, first.len()));
        assert_eq!(detail(&dir, "missing", None).unwrap().version_count, 0);
    }
    #[test] fn values_are_described_safely() {
        for (value, format) in [(&b" {\"a\":1}"[..], "json"), (b"[1]", "json"), (b"{bad", "text"), (b"42", "text"), (b"", "text"), (&[0xff, 0x00], "binary")] {
            assert_eq!(summarize(value).format, format, "{value:?}");
        }
        assert_eq!(summarize(&[0xff, 0x00]).preview, "ff00");
        let long = "語".repeat(MAX_TEXT_BYTES / 3 + 10);
        assert_eq!(summarize(long.as_bytes()).preview.chars().count(), PREVIEW_CHARS);
        let shown = describe(long.as_bytes());
        assert!(shown.clipped && shown.text.unwrap().chars().all(|c| c == '語'));
        assert_eq!(shown.hex.len(), MAX_HEX_BYTES * 2);
        let binary = describe(&vec![0xff; MAX_HEX_BYTES + 1]);
        assert!(binary.clipped && binary.text.is_none());
        assert!(!describe(b"ok").clipped);
    }
    #[test] fn version_list_is_bounded() {
        let dir = store(&(0..MAX_VERSIONS + 5).map(|n| put("n", "a", n.to_string().as_bytes())).collect::<Vec<_>>());
        let detail = detail(&dir, "a", None).unwrap();
        assert_eq!((detail.version_count, detail.versions.len()), (MAX_VERSIONS + 5, MAX_VERSIONS));
        assert_eq!(detail.versions[0].value.as_ref().unwrap().preview, (MAX_VERSIONS + 4).to_string());
    }
    #[test] fn log_pages_backwards() {
        let dir = store(&["1", "2", "3", "4", "5"].map(|key| put("n", key, b"v")));
        let mut seen = Vec::new();
        let mut before = None;
        loop {
            let page = log_page(&dir, before, 2);
            seen.extend(page.records.into_iter().map(|record| record.key));
            before = page.next;
            if before.is_none() { break; }
        }
        assert_eq!(seen, ["5", "4", "3", "2", "1"]);
    }
    #[test] fn damaged_store_is_readable_only_before_the_damage() {
        let good = put("n", "a", b"1");
        let dir = store(&[good.clone(), b"garbage-garbage".to_vec()]);
        for at in [None, Some(good.len() + 1)] {
            assert!(matches!(page(&dir, "", None, None, at), Err(ApiError::Database(m)) if m.contains("kv.wal") && m.contains("magic")));
            assert!(detail(&dir, "a", at).is_err());
        }
        assert_eq!(state(&dir, Some(good.len())).len(), 1);
        assert_eq!(detail(&dir, "a", Some(good.len())).unwrap().version_count, 1);
        let log = log_page(&dir, None, 10);
        assert_eq!((log.records.len(), log.damage.map(|d| d.offset)), (1, Some(good.len())));
    }
    #[test] fn rejects_unknown_stores_and_offsets() {
        let dir = store(&[put("n", "a", b"1")]);
        for name in ["nope", "../kv", "kv.wal", ""] {
            let error = log(dir.path(), &LogRequest { store: name.into(), before: None, limit: None }).unwrap_err();
            assert!(matches!(&error, ApiError::Unsupported(m) if m.contains("Available stores: kv")), "{error}");
        }
        assert!(matches!(page(&dir, "", None, None, Some(9999)), Err(ApiError::Unsupported(m)) if m.contains("past the end")));
        let empty = tempfile::tempdir().unwrap();
        assert!(matches!(open(empty.path(), "kv"), Err(ApiError::Unsupported(m)) if m.contains("none")));
    }
    #[test] fn display_path_drops_the_verbatim_prefix() {
        assert_eq!(display_path(Path::new(r"\\?\F:\data")), r"F:\data");
        assert_eq!(display_path(Path::new(r"\\?\UNC\host\share")), r"\\host\share");
        assert_eq!(display_path(Path::new("data")), "data");
    }
}
