# Test Design: `backend/src/pithos_tools.rs`

Source: `backend/src/pithos_tools.rs`

Source-SHA256: `5a4c29960235b50012cfa95aefddac8b3ac49b153e692f03b0ec742f36535523`

## Test Strategy

Inline unit tests build WAL files with the encoder shared from `pithos.rs` tests. HTTP behavior is covered in `backend/tests/api_http.rs` against the golden fixtures. Line coverage must be above 90 percent.

## Test Cases

| Case ID | Input / Setup | Expected Outcome | Test Location |
| --- | --- | --- | --- |
| TC-001 | Overwrites and deletes in two namespaces | Counts, live and reclaimable bytes, and namespaces are exact | `backend/src/pithos_tools.rs::tests::overview_counts_operations_and_space` |
| TC-002 | One healthy and one torn store | Both listed; the torn one reports offset, reason and intact statistics | `backend/src/pithos_tools.rs::tests::overview_reports_damage_without_hiding_stores` |
| TC-003 | Five keys, prefix, limits 0, 2 and 5000 | Keyset paging visits each key once and `total` ignores the page | `backend/src/pithos_tools.rs::tests::entries_page_through_a_prefix` |
| TC-004 | `at` on each frame boundary and mid-frame | State equals the frames that end at or before `at` | `backend/src/pithos_tools.rs::tests::time_travel_applies_frames_up_to_the_offset` |
| TC-005 | Put, put, delete of one key | Versions newest first; value null now and present at an earlier offset | `backend/src/pithos_tools.rs::tests::entry_lists_versions_newest_first` |
| TC-006 | JSON, scalar, text, binary, empty and over-long values | Correct format, preview, hex and `clipped`; no split characters | `backend/src/pithos_tools.rs::tests::values_are_described_safely` |
| TC-007 | More than 200 versions of a key | 200 newest returned with the full count | `backend/src/pithos_tools.rs::tests::version_list_is_bounded` |
| TC-008 | Log of five records, page size 2 | Newest first and every record exactly once | `backend/src/pithos_tools.rs::tests::log_pages_backwards` |
| TC-009 | Damaged store with and without `at` | Error without `at` or past the damage, data at or before it; the log returns intact records and the damage | `backend/src/pithos_tools.rs::tests::damaged_store_is_readable_only_before_the_damage` |
| TC-010 | Unknown store, path-like store name, `at` past the end | `Unsupported` error | `backend/src/pithos_tools.rs::tests::rejects_unknown_stores_and_offsets` |
| TC-011 | Windows verbatim and UNC verbatim paths | Prefix removed so the path can be pasted | `backend/src/pithos_tools.rs::tests::display_path_drops_the_verbatim_prefix` |

## Boundary & Failure Cases

- Empty WAL file: healthy store with zero records.
- Multi-byte text at a cut position.

## Regression Scope

- `pithos.rs` replay errors must keep their wording after the move to the shared frame iterator.
