# Technical Design: `backend/src/postgres.rs`

Source: `backend/src/postgres.rs`

Source-SHA256: `a9681021376940ab442456e2d65d9114c019970f4dd5d56d739c21b3094cb78d`

## Responsibility

`postgres.rs` reads a local PostgreSQL server. It never writes.

- Every request opens its own connection and one `READ ONLY` transaction with a 5-second statement timeout.
- Only loopback hosts are accepted, because the connection is not encrypted. `Debug` output and parse errors never contain the URL.
- Queries are wrapped in a subquery that casts each column to text and limits the rows, so that any type can be shown. Integers, floats and booleans are converted back to JSON values.
- `:name` parameters are rewritten to `$n` outside quotes, comments and casts, and sent as text, so that the server converts them to the expected type.

## Dependencies

`tables.rs`: types, `browse_sql`, `references`. `lib.rs`: `check_statement`, `integer`, `quoted`. Crates: `postgres`, `bytes`, `serde_json`.

## Public Contract

- `Target::parse(url, password) -> Result<Target, String>`; `Target::is_url`.
- `inspect`, `details`, `browse` and `run_query` return the same types as the SQLite functions. Tables outside `public` are named `schema.table`, and `sql_name` holds the quoted form.
- `ddl` is given for views only; PostgreSQL does not store table DDL.
- `has_multiple_statements` does not know dollar quoting, so a `;` inside `$$...$$` is refused.

## Change Notes

New module.
