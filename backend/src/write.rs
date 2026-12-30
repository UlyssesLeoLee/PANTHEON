//! Opt-in SQLite writes: row edits and SQL scripts. Every request is one transaction.
use crate::{inspect_db, quoted, tables::{no_such_table, sqlite_value}, ApiError};
use fallible_iterator::FallibleIterator;
use rusqlite::{hooks::{AuthAction, AuthContext, Authorization}, params_from_iter, Batch, Connection, OpenFlags, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{path::PathBuf, time::{Duration, Instant}};

const MAX_CHANGES: usize = 20_000;
const TIME_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
pub enum Change {
    Insert { values: Map<String, Value> },
    /// `original` holds the values the user saw, so that a concurrent change is never overwritten.
    Update { key: Map<String, Value>, original: Map<String, Value>, values: Map<String, Value> },
    Delete { key: Map<String, Value> },
}

#[derive(Debug, Deserialize)]
pub struct EditRequest { pub table: String, pub changes: Vec<Change> }
#[derive(Debug, Serialize)]
pub struct EditReport { pub applied: usize }

#[derive(Debug, Deserialize)]
pub struct ExecuteRequest {
    pub sql: String,
    /// `false` runs the script, reports its effect and rolls it back.
    #[serde(default)]
    pub commit: bool,
}
#[derive(Debug, Serialize)]
pub struct StatementReport { pub sql: String, pub affected: u64, pub rows: usize }
#[derive(Debug, Serialize)]
pub struct ExecuteReport { pub statements: Vec<StatementReport>, pub committed: bool }

fn open(path: &PathBuf) -> Result<Connection, ApiError> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    conn.busy_timeout(Duration::from_secs(2))?;
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    let started = Instant::now();
    conn.progress_handler(1000, Some(move || started.elapsed() > TIME_LIMIT));
    Ok(conn)
}

pub fn edit(path: &PathBuf, request: &EditRequest) -> Result<EditReport, ApiError> {
    if request.changes.len() > MAX_CHANGES { return Err(ApiError::Unsupported(format!("At most {MAX_CHANGES} changes are allowed per request"))); }
    let schema = inspect_db(path)?;
    let table = schema.tables.iter().find(|t| t.name == request.table && !t.view).ok_or_else(|| no_such_table(&request.table))?;
    let keys: Vec<&str> = table.columns.iter().filter(|c| c.primary_key).map(|c| c.name.as_str()).collect();
    let known = |values: &Map<String, Value>| match values.keys().find(|k| !table.columns.iter().any(|c| c.name == **k)) {
        Some(name) => Err(ApiError::Unsupported(format!("No such column: {name}"))),
        None => Ok(()),
    };
    let whole_key = |key: &Map<String, Value>| {
        if keys.is_empty() { return Err(ApiError::Unsupported("This table has no primary key, so its rows cannot be edited safely".into())); }
        if key.len() == keys.len() && keys.iter().all(|k| key.contains_key(*k)) { Ok(()) } else { Err(ApiError::Unsupported(format!("The key must contain exactly: {}", keys.join(", ")))) }
    };
    let list = |values: &Map<String, Value>, suffix: &str, joiner: &str| values.keys().map(|k| format!("{}{suffix}", quoted(k))).collect::<Vec<_>>().join(joiner);
    let name = quoted(&table.name);
    let mut conn = open(path)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (i, change) in request.changes.iter().enumerate() {
        let (sql, values): (String, Vec<&Value>) = match change {
            Change::Insert { values } if values.is_empty() => (format!("INSERT INTO {name} DEFAULT VALUES"), vec![]),
            Change::Insert { values } => {
                known(values)?;
                (format!("INSERT INTO {name} ({}) VALUES ({})", list(values, "", ", "), vec!["?"; values.len()].join(", ")), values.values().collect())
            }
            Change::Update { key, original, values } => {
                known(values)?;
                whole_key(key)?;
                if values.is_empty() || values.len() != original.len() || values.keys().any(|k| !original.contains_key(k)) {
                    return Err(ApiError::Unsupported("An update needs the original value of every changed column".into()));
                }
                (format!("UPDATE {name} SET {} WHERE {} AND {}", list(values, " = ?", ", "), list(key, " IS ?", " AND "), list(original, " IS ?", " AND ")),
                 values.values().chain(key.values()).chain(original.values()).collect())
            }
            Change::Delete { key } => {
                whole_key(key)?;
                (format!("DELETE FROM {name} WHERE {}", list(key, " IS ?", " AND ")), key.values().collect())
            }
        };
        let values = values.into_iter().map(sqlite_value).collect::<Result<Vec<_>, _>>()?;
        let affected = tx.prepare_cached(&sql).and_then(|mut s| s.execute(params_from_iter(values)))
            .map_err(|e| ApiError::Database(format!("change {}: {e}; nothing was saved", i + 1)))?;
        if affected != 1 { return Err(ApiError::Unsupported(format!("Change {} matched {affected} rows: the row was changed or deleted since it was loaded; nothing was saved", i + 1))); }
    }
    tx.commit()?;
    println!("WRITE table={} changes={}", table.name, request.changes.len());
    Ok(EditReport { applied: request.changes.len() })
}

/// Keeps a script inside its database file and inside the transaction opened for it.
fn authorize(context: AuthContext<'_>) -> Authorization {
    match context.action {
        AuthAction::Attach { .. } | AuthAction::Detach { .. } | AuthAction::Pragma { .. } | AuthAction::Transaction { .. } | AuthAction::Savepoint { .. } => Authorization::Deny,
        _ => Authorization::Allow,
    }
}

pub fn execute(path: &PathBuf, request: &ExecuteRequest) -> Result<ExecuteReport, ApiError> {
    let mut conn = open(path)?;
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.authorizer(Some(authorize));
    let mut statements = Vec::new();
    let mut batch = Batch::new(&tx, &request.sql);
    loop {
        let failed = |e: rusqlite::Error| ApiError::Database(format!("statement {}: {e}; the script was rolled back", statements.len() + 1));
        let Some(mut statement) = batch.next().map_err(failed)? else { break };
        if statement.parameter_count() > 0 { return Err(ApiError::Unsupported("Scripts cannot contain parameters".into())); }
        let sql: String = statement.expanded_sql().unwrap_or_default().chars().take(200).collect();
        let before = tx.total_changes();
        let mut rows = 0;
        let mut cursor = statement.query([]).map_err(failed)?;
        while cursor.next().map_err(failed)?.is_some() { rows += 1; }
        drop(cursor);
        // DDL leaves the counter of the previous statement in place.
        let affected = if tx.total_changes() == before { 0 } else { tx.changes() };
        statements.push(StatementReport { sql, affected, rows });
    }
    if statements.is_empty() { return Err(ApiError::Unsupported("The script contains no statement".into())); }
    tx.authorizer(None::<fn(AuthContext<'_>) -> Authorization>);
    if request.commit { tx.commit()?; println!("WRITE script statements={}", statements.len()); } else { tx.rollback()?; }
    Ok(ExecuteReport { statements, committed: request.commit })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        Connection::open(&path).unwrap().execute_batch(
            "CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT NOT NULL, note TEXT);
             CREATE TABLE pets(id INTEGER PRIMARY KEY, owner INTEGER NOT NULL REFERENCES users(id));
             CREATE TABLE loose(v TEXT);
             CREATE VIEW names AS SELECT name FROM users;
             INSERT INTO users VALUES(1,'Ada',NULL),(9007199254740993,'Big',NULL); INSERT INTO pets VALUES(1,1);",
        ).unwrap();
        (dir, path)
    }
    fn run_edit(path: &PathBuf, table: &str, changes: Value) -> Result<EditReport, ApiError> { edit(path, &serde_json::from_value(json!({"table":table,"changes":changes})).unwrap()) }
    fn run(path: &PathBuf, sql: &str, commit: bool) -> Result<ExecuteReport, ApiError> { execute(path, &ExecuteRequest { sql: sql.into(), commit }) }
    fn dump(path: &PathBuf) -> String { Connection::open(path).unwrap().query_row("SELECT group_concat(id||':'||name||':'||ifnull(note,'-'),'|') FROM (SELECT * FROM users ORDER BY id)", [], |r| r.get(0)).unwrap() }

    #[test]
    fn edits_apply_together() {
        let (_dir, path) = sample();
        let report = run_edit(&path, "users", json!([
            {"op":"insert","values":{"id":2,"name":"Bob"}},
            {"op":"update","key":{"id":1},"original":{"name":"Ada","note":null},"values":{"name":"O'Ada","note":"n"}},
            {"op":"update","key":{"id":"9007199254740993"},"original":{"name":"Big"},"values":{"name":"Huge"}},
            {"op":"delete","key":{"id":2}},
        ])).unwrap();
        assert_eq!((report.applied, dump(&path).as_str()), (4, "1:O'Ada:n|9007199254740993:Huge:-"));
        assert_eq!(run_edit(&path, "loose", json!([{"op":"insert","values":{}}])).unwrap().applied, 1);
    }

    #[test]
    fn any_failure_leaves_the_database_unchanged() {
        let (_dir, path) = sample();
        let before = dump(&path);
        let good = json!({"op":"insert","values":{"id":5,"name":"Eve"}});
        for bad in [
            json!({"op":"update","key":{"id":1},"original":{"name":"stale"},"values":{"name":"x"}}),
            json!({"op":"update","key":{"id":1},"original":{},"values":{"name":"x"}}),
            json!({"op":"update","key":{},"original":{"name":"Ada"},"values":{"name":"x"}}),
            json!({"op":"delete","key":{"name":"Ada"}}),
            json!({"op":"delete","key":{"id":77}}),
            json!({"op":"delete","key":{"id":1}}),
            json!({"op":"insert","values":{"id":1,"name":"dup"}}),
            json!({"op":"insert","values":{"name) VALUES('x'); --":1}}),
            json!({"op":"insert","values":{"name":{}}}),
        ] {
            assert!(run_edit(&path, "users", json!([good.clone(), bad.clone()])).is_err(), "{bad}");
            assert_eq!(dump(&path), before, "{bad}");
        }
        assert!(run_edit(&path, "names", json!([{"op":"insert","values":{"name":"x"}}])).is_err());
        let error = run_edit(&path, "loose", json!([{"op":"delete","key":{}}])).unwrap_err().to_string();
        assert!(error.contains("no primary key"), "{error}");
        let many = EditRequest { table: "loose".into(), changes: (0..=MAX_CHANGES).map(|_| Change::Insert { values: Map::new() }).collect() };
        assert!(edit(&path, &many).is_err());
    }

    #[test]
    fn scripts_preview_then_commit() {
        let (_dir, path) = sample();
        let before = dump(&path);
        let sql = "CREATE TABLE extra(a); INSERT INTO extra VALUES(';'),(2); UPDATE users SET note='n'; SELECT * FROM extra; DROP TABLE loose -- end";
        let report = run(&path, sql, false).unwrap();
        assert_eq!(report.statements.iter().map(|s| (s.affected, s.rows)).collect::<Vec<_>>(), [(0, 0), (2, 0), (2, 0), (0, 2), (0, 0)]);
        assert_eq!((report.committed, dump(&path)), (false, before));
        assert!(run(&path, sql, true).unwrap().committed);
        assert_eq!(dump(&path), "1:Ada:n|9007199254740993:Big:n");
    }

    #[test]
    fn scripts_cannot_leave_their_transaction_or_file() {
        let (dir, path) = sample();
        let before = dump(&path);
        let other = dir.path().join("other.db");
        for escape in [
            "COMMIT".into(), "ROLLBACK".into(), "SAVEPOINT a".into(), "PRAGMA writable_schema = 1".into(), "DETACH main".into(),
            format!("ATTACH '{}' AS o", other.display()), format!("VACUUM INTO '{}'", other.display()),
            "INSERT OR ROLLBACK INTO users VALUES(1,'dup',NULL)".into(), "UPDATE users SET name=NULL".into(), "SELECT ?".into(), "not sql".into(),
        ] as [String; 11] {
            let script = format!("DELETE FROM pets; {escape}; DELETE FROM users");
            assert!(run(&path, &script, true).is_err(), "{escape}");
            assert_eq!(dump(&path), before, "{escape}");
        }
        assert!(!other.exists());
        assert!(run(&path, " -- nothing", true).is_err());
        assert!(run(&path, "DELETE FROM users WHERE id=1", true).is_err());
        assert_eq!(dump(&path), before);
    }
}
