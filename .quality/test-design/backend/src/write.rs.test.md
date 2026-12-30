# Test Design: `backend/src/write.rs`

Source: `backend/src/write.rs`

Source-SHA256: `92d4f6d066fef5bac87176023545b5c871467a4b05130c7f8c62b468157ec086`

## Test Strategy

Inline unit tests use temporary databases. HTTP behavior is covered in `backend/tests/api_http.rs`. Line coverage must be above 90 percent.

## Test Cases

| Case ID | Input / Setup | Expected Outcome | Test Location |
| --- | --- | --- | --- |
| TC-001 | Insert, update with quotes and a 64-bit key, delete; default values | All applied | `backend/src/write.rs::tests::edits_apply_together` |
| TC-002 | A valid insert followed by a stale value, missing original, wrong key, missing row, constraint violations, hostile column name; views; no key; too many changes | Error and an unchanged database | `backend/src/write.rs::tests::any_failure_leaves_the_database_unchanged` |
| TC-003 | Mixed DDL, DML and SELECT without and with commit | Same report; changes only after commit | `backend/src/write.rs::tests::scripts_preview_then_commit` |
| TC-004 | Transaction control, PRAGMA, ATTACH, VACUUM INTO, `OR ROLLBACK`, constraint errors in mid-script | Error, unchanged database and no new file | `backend/src/write.rs::tests::scripts_cannot_leave_their_transaction_or_file` |

## Regression Scope

- `frontend/app/table.tsx` and `frontend/app/editor.tsx`, which consume the JSON.
