# Technical Design: `backend/src/tables.rs`

Source: `backend/src/tables.rs`

Source-SHA256: `85c96a02f3c688a7dbec0525e92c9d6e64a636c7770d597d4dbcf6888557a6f2`

## Responsibility

`tables.rs` holds the request and response types for table details and filtered browsing, the SQL builder shared by SQLite and PostgreSQL, and the SQLite implementation.

- `browse_sql` accepts identifiers only when they match the table metadata, quotes them, and binds every value. Operators come from a fixed list.
- The primary key is appended to the sort order, so that pages neither repeat nor skip rows of unchanged data. Each page is a separate read.
- `total` is `null` when counting exceeds the time limit; the rows are still returned.

## Dependencies

`lib.rs`: `connect`, `inspect_db`, `quoted`, `value_to_json`. Crates: `rusqlite`, `serde`, `serde_json`.

## Public Contract

- `sqlite_details(path, DetailsRequest { table }) -> Details { name, columns, defaults, indexes, foreign_keys, referenced_by, ddl }`.
- `sqlite_browse(path, BrowseRequest { table, filters, sort, limit, offset }) -> BrowsePage { columns, rows, truncated, total }`. `limit` defaults to 100 and is clamped to 1..1000. Filter operators: `=`, `<>`, `<`, `<=`, `>`, `>=`, `contains` (case-insensitive for ASCII), `null`, `not_null`.
- `sqlite_value` converts JSON scalars to bind values; arrays and objects are refused.
- Unknown tables, columns and operators are `ApiError::Unsupported`.

## Change Notes

New module.
