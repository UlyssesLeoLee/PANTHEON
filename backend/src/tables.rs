//! Table details and filtered browsing, shared by the SQLite and PostgreSQL backends.
use crate::{connect, inspect_db, quoted, value_to_json, ApiError, Column, ForeignKey, QueryResponse};
use rusqlite::{params_from_iter, types::Value as SqlValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Debug, Deserialize)]
pub struct DetailsRequest { pub table: String }

#[derive(Debug, Serialize)]
pub struct IndexInfo { pub name: String, pub unique: bool, pub columns: Vec<String> }

/// A foreign key of another table that points at this one.
#[derive(Debug, Serialize)]
pub struct Reference { pub table: String, pub from: String, pub to: String }

#[derive(Debug, Serialize)]
pub struct Details {
    pub name: String,
    pub columns: Vec<Column>,
    /// Default value expressions, in column order.
    pub defaults: Vec<Option<String>>,
    pub indexes: Vec<IndexInfo>,
    pub foreign_keys: Vec<ForeignKey>,
    pub referenced_by: Vec<Reference>,
    /// The DDL stored by the database; `None` when it does not keep the original text.
    pub ddl: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Filter { pub column: String, pub op: String, #[serde(default)] pub value: Value }

#[derive(Debug, Deserialize)]
pub struct Sort { pub column: String, #[serde(default)] pub desc: bool }

#[derive(Debug, Deserialize)]
pub struct BrowseRequest {
    pub table: String,
    #[serde(default)]
    pub filters: Vec<Filter>,
    pub sort: Option<Sort>,
    pub limit: Option<usize>,
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Serialize)]
pub struct BrowsePage {
    #[serde(flatten)]
    pub result: QueryResponse,
    /// Rows matching the filters; `None` when counting took too long.
    pub total: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dialect { Sqlite, Postgres }

/// The row query and the count query of one browse request, with their shared bind values.
#[derive(Debug)]
pub struct BrowseSql { pub rows: String, pub count: String, pub values: Vec<Value>, pub limit: usize }

pub fn no_such_table(name: &str) -> ApiError { ApiError::Unsupported(format!("No such table: {name}")) }

/// Builds the browse SQL. Identifiers must match the metadata in `columns`; values are always bound.
pub fn browse_sql(reference: &str, columns: &[Column], request: &BrowseRequest, dialect: Dialect) -> Result<BrowseSql, ApiError> {
    let column = |name: &str| {
        columns.iter().find(|c| c.name == name).map(|c| quoted(&c.name))
            .ok_or_else(|| ApiError::Unsupported(format!("No such column: {name}")))
    };
    let mut conditions = Vec::new();
    let mut values = Vec::new();
    for filter in &request.filters {
        let name = column(&filter.column)?;
        let mut bind = || {
            values.push(filter.value.clone());
            match dialect { Dialect::Sqlite => format!("?{}", values.len()), Dialect::Postgres => format!("${}", values.len()) }
        };
        conditions.push(match (filter.op.as_str(), dialect) {
            ("=" | "<>" | "<" | "<=" | ">" | ">=", _) => format!("{name} {} {}", filter.op, bind()),
            ("contains", Dialect::Sqlite) => format!("instr(lower(CAST({name} AS TEXT)), lower({})) > 0", bind()),
            ("contains", Dialect::Postgres) => format!("position(lower({}) in lower({name}::text)) > 0", bind()),
            ("null", _) => format!("{name} IS NULL"),
            ("not_null", _) => format!("{name} IS NOT NULL"),
            (op, _) => return Err(ApiError::Unsupported(format!("Unknown filter operator: {op}"))),
        });
    }
    let filter = if conditions.is_empty() { String::new() } else { format!(" WHERE {}", conditions.join(" AND ")) };
    // The primary key breaks ties, so that pages neither repeat nor skip rows.
    let mut order = Vec::new();
    if let Some(sort) = &request.sort { order.push(format!("{}{}", column(&sort.column)?, if sort.desc { " DESC" } else { "" })); }
    order.extend(columns.iter().filter(|c| c.primary_key && request.sort.as_ref().is_none_or(|s| s.column != c.name)).map(|c| quoted(&c.name)));
    let order = if order.is_empty() { String::new() } else { format!(" ORDER BY {}", order.join(", ")) };
    let limit = request.limit.unwrap_or(100).clamp(1, 1000);
    Ok(BrowseSql {
        rows: format!("SELECT * FROM {reference}{filter}{order} LIMIT {} OFFSET {}", limit + 1, request.offset),
        count: format!("SELECT count(*) FROM {reference}{filter}"),
        values,
        limit,
    })
}

/// Converts a JSON scalar to a SQLite bind value.
pub fn sqlite_value(value: &Value) -> Result<SqlValue, ApiError> {
    Ok(match value {
        Value::Null => SqlValue::Null,
        Value::Bool(b) => SqlValue::Integer(i64::from(*b)),
        Value::Number(n) => match n.as_i64() { Some(i) => SqlValue::Integer(i), None => SqlValue::Real(n.as_f64().unwrap_or(f64::NAN)) },
        Value::String(s) => SqlValue::Text(s.clone()),
        Value::Array(_) | Value::Object(_) => return Err(ApiError::Unsupported("Values must be text, numbers, booleans or null".into())),
    })
}

pub fn sqlite_details(path: &PathBuf, request: &DetailsRequest) -> Result<Details, ApiError> {
    let schema = inspect_db(path)?;
    let table = schema.tables.iter().find(|t| t.name == request.table).ok_or_else(|| no_such_table(&request.table))?;
    let conn = connect(path)?;
    let name = quoted(&table.name);
    let defaults = conn.prepare(&format!("PRAGMA table_info({name})"))?.query_map([], |r| r.get(4))?.collect::<Result<Vec<_>, _>>()?;
    let mut indexes = Vec::new();
    for (index, unique) in conn.prepare(&format!("PRAGMA index_list({name})"))?.query_map([], |r| Ok((r.get::<_, String>(1)?, r.get(2)?)))?.collect::<Result<Vec<_>, _>>()? {
        // Expression columns have no name.
        let columns = conn.prepare(&format!("PRAGMA index_info({})", quoted(&index)))?
            .query_map([], |r| Ok(r.get::<_, Option<String>>(2)?.unwrap_or_else(|| "(expression)".into())))?.collect::<Result<Vec<_>, _>>()?;
        indexes.push(IndexInfo { name: index, unique, columns });
    }
    let ddl = conn.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL AND (name = ?1 OR (tbl_name = ?1 AND type IN ('index', 'trigger'))) ORDER BY type NOT IN ('table', 'view'), name")?
        .query_map([&table.name], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(Details {
        name: table.name.clone(),
        columns: table.columns.clone(),
        defaults,
        indexes,
        foreign_keys: table.foreign_keys.clone(),
        referenced_by: references(&schema.tables, &table.name),
        ddl: Some(ddl.iter().map(|sql| format!("{sql};")).collect::<Vec<_>>().join("\n\n")),
    })
}

/// Collects the foreign keys that point at `name`. SQLite table names are case-insensitive.
pub fn references(tables: &[crate::TableInfo], name: &str) -> Vec<Reference> {
    tables.iter().flat_map(|t| t.foreign_keys.iter().map(move |k| (t, k))).filter(|(_, k)| k.to_table.eq_ignore_ascii_case(name))
        .map(|(t, k)| Reference { table: t.name.clone(), from: k.from.clone(), to: k.to.clone() }).collect()
}

pub fn sqlite_browse(path: &PathBuf, request: &BrowseRequest) -> Result<BrowsePage, ApiError> {
    let schema = inspect_db(path)?;
    let table = schema.tables.iter().find(|t| t.name == request.table).ok_or_else(|| no_such_table(&request.table))?;
    let sql = browse_sql(&quoted(&table.name), &table.columns, request, Dialect::Sqlite)?;
    let values = sql.values.iter().map(sqlite_value).collect::<Result<Vec<_>, _>>()?;
    let conn = connect(path)?;
    let mut statement = conn.prepare(&sql.rows)?;
    let columns: Vec<String> = statement.column_names().iter().map(|s| s.to_string()).collect();
    let mut data = Vec::new();
    let mut rows = statement.query(params_from_iter(&values))?;
    while let Some(row) = rows.next()? {
        data.push((0..columns.len()).map(|i| row.get_ref(i).map(value_to_json)).collect::<Result<Vec<_>, _>>()?);
    }
    let truncated = data.len() > sql.limit;
    data.truncate(sql.limit);
    let total = conn.query_row(&sql.count, params_from_iter(&values), |r| r.get(0)).ok();
    Ok(BrowsePage { result: QueryResponse { columns, rows: data, truncated }, total })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;

    fn sample() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.db");
        Connection::open(&path).unwrap().execute_batch(
            "CREATE TABLE users(id INTEGER PRIMARY KEY, name TEXT NOT NULL DEFAULT 'x', score REAL);
             CREATE TABLE pets(id INTEGER PRIMARY KEY, owner INTEGER REFERENCES users, name TEXT);
             CREATE UNIQUE INDEX pets_name ON pets(name, lower(name));
             CREATE VIEW adults AS SELECT * FROM users;
             INSERT INTO users VALUES(1,'Ada',1.5),(2,'bob',NULL),(3,'Adam',1.5);",
        ).unwrap();
        (dir, path)
    }
    fn browse(path: &PathBuf, request: Value) -> Result<BrowsePage, ApiError> { sqlite_browse(path, &serde_json::from_value(request).unwrap()) }
    fn ids(page: &BrowsePage) -> Vec<i64> { page.result.rows.iter().map(|r| r[0].as_i64().unwrap()).collect() }

    #[test]
    fn details_cover_indexes_defaults_and_both_key_directions() {
        let (_dir, path) = sample();
        let users = sqlite_details(&path, &DetailsRequest { table: "users".into() }).unwrap();
        assert_eq!(users.defaults, [None, Some("'x'".to_string()), None]);
        assert_eq!((users.referenced_by[0].table.as_str(), users.referenced_by[0].from.as_str(), users.referenced_by[0].to.as_str()), ("pets", "owner", "id"));
        let pets = sqlite_details(&path, &DetailsRequest { table: "pets".into() }).unwrap();
        assert!(pets.indexes[0].unique);
        assert_eq!(pets.indexes[0].columns, ["name", "(expression)"]);
        assert_eq!(pets.foreign_keys[0].to, "id");
        let ddl = pets.ddl.unwrap();
        assert!(ddl.starts_with("CREATE TABLE pets") && ddl.contains(";\n\nCREATE UNIQUE INDEX"), "{ddl}");
        assert!(sqlite_details(&path, &DetailsRequest { table: "adults".into() }).unwrap().ddl.unwrap().starts_with("CREATE VIEW"));
        assert!(sqlite_details(&path, &DetailsRequest { table: "none".into() }).is_err());
    }

    #[test]
    fn browse_filters_sorts_and_pages() {
        let (_dir, path) = sample();
        let page = browse(&path, json!({"table":"users","limit":2})).unwrap();
        assert_eq!((ids(&page), page.result.truncated, page.total), (vec![1, 2], true, Some(3)));
        let page = browse(&path, json!({"table":"users","limit":2,"offset":2})).unwrap();
        assert_eq!((ids(&page), page.result.truncated), (vec![3], false));
        let page = browse(&path, json!({"table":"users","sort":{"column":"score","desc":true}})).unwrap();
        assert_eq!(ids(&page), [1, 3, 2]);
        let page = browse(&path, json!({"table":"users","sort":{"column":"id","desc":true}})).unwrap();
        assert_eq!(ids(&page), [3, 2, 1]);
        for (filter, expected) in [
            (json!({"column":"name","op":"contains","value":"AD"}), vec![1, 3]),
            (json!({"column":"id","op":">=","value":"2"}), vec![2, 3]),
            (json!({"column":"score","op":"null"}), vec![2]),
            (json!({"column":"score","op":"not_null"}), vec![1, 3]),
            (json!({"column":"name","op":"=","value":"x' OR 1=1 --"}), vec![]),
        ] {
            let page = browse(&path, json!({"table":"users","filters":[filter]})).unwrap();
            assert_eq!((ids(&page), page.total), (expected.clone(), Some(expected.len() as i64)));
        }
        assert_eq!(browse(&path, json!({"table":"adults"})).unwrap().total, Some(3));
    }

    #[test]
    fn browse_rejects_unknown_names_operators_and_values() {
        let (_dir, path) = sample();
        for request in [
            json!({"table":"users; DROP TABLE users"}),
            json!({"table":"users","filters":[{"column":"1=1 OR id","op":"=","value":1}]}),
            json!({"table":"users","filters":[{"column":"id","op":"= 1 OR","value":1}]}),
            json!({"table":"users","filters":[{"column":"id","op":"=","value":[1]}]}),
            json!({"table":"users","sort":{"column":"random()"}}),
        ] {
            assert!(matches!(browse(&path, request.clone()), Err(ApiError::Unsupported(_))), "{request}");
        }
    }

    #[test]
    fn postgres_sql_uses_numbered_placeholders() {
        let columns = [Column { name: "a\"b".into(), data_type: "text".into(), not_null: false, primary_key: false }];
        let request = serde_json::from_value(json!({"table":"t","filters":[{"column":"a\"b","op":"contains","value":"x"},{"column":"a\"b","op":"=","value":"y"}]})).unwrap();
        let sql = browse_sql("\"s\".\"t\"", &columns, &request, Dialect::Postgres).unwrap();
        assert_eq!(sql.rows, "SELECT * FROM \"s\".\"t\" WHERE position(lower($1) in lower(\"a\"\"b\"::text)) > 0 AND \"a\"\"b\" = $2 LIMIT 101 OFFSET 0");
        assert_eq!(sql.values, [json!("x"), json!("y")]);
    }

    #[test]
    fn json_scalars_become_bind_values() {
        assert_eq!(sqlite_value(&json!(true)).unwrap(), SqlValue::Integer(1));
        assert_eq!(sqlite_value(&json!(1.5)).unwrap(), SqlValue::Real(1.5));
        assert_eq!(sqlite_value(&json!(null)).unwrap(), SqlValue::Null);
        assert!(sqlite_value(&json!({})).is_err());
    }
}
