# Test Design: `backend/src/postgres.rs`

Source: `backend/src/postgres.rs`

Source-SHA256: `a9681021376940ab442456e2d65d9114c019970f4dd5d56d739c21b3094cb78d`

## Test Strategy

Inline unit tests use temporary databases. HTTP behavior is covered in `backend/tests/api_http.rs`. Line coverage must be above 90 percent.

## Test Cases

| Case ID | Input / Setup | Expected Outcome | Test Location |
| --- | --- | --- | --- |
| TC-001 | Local, remote, mixed, `hostaddr` and malformed URLs | Local accepted; others refused; no password in any text | `backend/src/postgres.rs::tests::targets_must_be_local_and_never_print_passwords` |
| TC-002 | Parameters next to strings, quoted names, casts and comments | Only real parameters are rewritten | `backend/src/postgres.rs::tests::named_parameters_become_positions` |
| TC-003 | 64-bit integers, NaN, bytea, numeric, null | Exact JSON values | `backend/src/postgres.rs::tests::cells_keep_their_type` |
| TC-004 | A real server with several schemas, composite keys, views, writes hidden in CTE and EXPLAIN ANALYZE | Exact metadata and rows; every write refused. Skipped without `PANTHEON_TEST_PG_URL` | `backend/src/postgres.rs::tests::reads_a_real_server` |

## Regression Scope

- `frontend/app/table.tsx` and `frontend/app/editor.tsx`, which consume the JSON.
