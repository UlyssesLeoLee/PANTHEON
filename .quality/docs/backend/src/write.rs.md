# Technical Design: `backend/src/write.rs`

Source: `backend/src/write.rs`

Source-SHA256: `92d4f6d066fef5bac87176023545b5c871467a4b05130c7f8c62b468157ec086`

## Responsibility

`write.rs` is the only module that opens a database for writing. It is reached only through `lib.rs::write_tool`.

- `edit` applies row changes in one immediate transaction. Updates and deletes must name the whole primary key, updates must carry the original value of each changed column, and each change must match exactly one row. Any failure rolls back everything.
- `execute` runs a script in one transaction and either commits it or, by default, rolls it back and reports the effect. An SQLite authorizer refuses `ATTACH`, `DETACH`, `PRAGMA`, transaction control and savepoints, so a script stays in its file and its transaction. `VACUUM INTO` fails inside a transaction.
- Foreign keys are enforced. Work stops after 30 seconds.

## Dependencies

`lib.rs`: `inspect_db`, `quoted`. `tables.rs`: `sqlite_value`, `no_such_table`. Crates: `rusqlite` (`hooks`), `fallible-iterator`, `serde`, `serde_json`.

## Public Contract

- `edit(path, EditRequest { table, changes }) -> EditReport { applied }`; at most 20,000 changes. `op` is `insert { values }`, `update { key, original, values }` or `delete { key }`.
- `execute(path, ExecuteRequest { sql, commit }) -> ExecuteReport { statements: [{ sql, affected, rows }], committed }`. Scripts cannot contain parameters.
- Committed writes print one line with the table and the number of changes, without values. There is no persistent audit log.

## Change Notes

New module.
