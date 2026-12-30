# Test Design: `backend/src/tables.rs`

Source: `backend/src/tables.rs`

Source-SHA256: `85c96a02f3c688a7dbec0525e92c9d6e64a636c7770d597d4dbcf6888557a6f2`

## Test Strategy

Inline unit tests use temporary databases. HTTP behavior is covered in `backend/tests/api_http.rs`. Line coverage must be above 90 percent.

## Test Cases

| Case ID | Input / Setup | Expected Outcome | Test Location |
| --- | --- | --- | --- |
| TC-001 | Table with defaults, expression index, implicit foreign key; a view; an unknown name | Exact defaults, index columns, both key directions, stored DDL; error | `backend/src/tables.rs::tests::details_cover_indexes_defaults_and_both_key_directions` |
| TC-002 | Limits, offsets, sorting, every operator, a hostile value | Exact rows, `truncated` and `total`; the value is only data | `backend/src/tables.rs::tests::browse_filters_sorts_and_pages` |
| TC-003 | SQL in table, column, operator and sort names; an array value | `Unsupported` | `backend/src/tables.rs::tests::browse_rejects_unknown_names_operators_and_values` |
| TC-004 | A quoted column name with two filters | Numbered PostgreSQL placeholders and escaped names | `backend/src/tables.rs::tests::postgres_sql_uses_numbered_placeholders` |
| TC-005 | Boolean, real, null and object | Matching bind values; object refused | `backend/src/tables.rs::tests::json_scalars_become_bind_values` |

## Regression Scope

- `frontend/app/table.tsx` and `frontend/app/editor.tsx`, which consume the JSON.
