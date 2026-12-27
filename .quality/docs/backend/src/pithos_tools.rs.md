# Technical Design: `backend/src/pithos_tools.rs`

Source: `backend/src/pithos_tools.rs`

Source-SHA256: `5a4c29960235b50012cfa95aefddac8b3ac49b153e692f03b0ec742f36535523`

## Responsibility

`pithos_tools.rs` provides the PITHOS-native features that do not fit the relational `Schema`/`QueryResponse` view: store health, a paged key browser, value inspection with version history, time travel, and the operation log. It is read-only, like `pithos.rs`, which owns discovery and frame decoding.

- **Health.** `overview` reports every store, including damaged ones. For a damaged store it gives the byte offset and reason of the first bad frame, and statistics for the intact part before it. One damaged store never hides the others.
- **Key browser.** `entries` lists one namespace in key order with a prefix filter and keyset paging. Values are returned as short previews.
- **Entry.** `entry` returns one value with its detected format, and every put and delete of that key, newest first.
- **Time travel.** `entries` and `entry` accept `at`, a WAL byte offset. A frame is applied only when it ends at or before `at`, the same rule as `polydb-backup replay --to-offset`. PITHOS frames carry no timestamp, so an offset is the only exact point in time.
- **Log.** `log` pages backwards through the raw operations of a store.

## Dependencies

- `pithos.rs`: `discover`, `read_file`, `records` (borrowed frame iterator), `Record`, `Damage`, `crate` error helpers.
- `lib.rs`: `ApiError`, and the routes that call this module on the blocking pool.
- Crates: `serde`, `serde_json`. No network, subprocess or environment access.

## Public Contract

- `overview(root) -> Result<Overview, ApiError>`; `Overview { root, stores }`. `StoreInfo { name, model, path, file_bytes, modified_ms, damage, intact_bytes, records, puts, deletes, live_keys, live_bytes, reclaimable_bytes, namespaces }`. `model` is `kv`, `document` or `unknown`, derived from the file stem because the WAL does not record it. `live_bytes` counts whole frames that still hold a current value; `reclaimable_bytes = intact_bytes - live_bytes`. A file that cannot be read or exceeds the size limit is an error of the whole request.
- `entries(root, EntriesRequest { store, namespace, prefix, after, limit, at }) -> EntriesPage { entries, next, total }`. `limit` defaults to 100 and is clamped to 1..500. `next` is the last key of the page when more keys follow, and is passed back as `after`. `total` counts all keys matching the prefix. An unknown namespace gives an empty page, because a namespace may not exist yet at `at`.
- `entry(root, EntryRequest { store, namespace, key, at }) -> EntryDetail { value, versions, version_count }`. `value` is null when the key is absent at that point. Text is cut at 256 KiB and the hex dump at 4 KiB, and `clipped` reports a cut. `versions` holds at most the 200 newest and always covers the readable log, not only the part before `at`.
- `log(root, LogRequest { store, before, limit }) -> LogPage { records, next, damage }`, newest first. `before` is exclusive; `next` is the offset to pass as `before`.
- `format` is `json` (UTF-8 text that parses as a JSON object or array), `text` or `binary`.
- Fail-closed rule: `entries` and `entry` on a damaged store fail unless `at` is at or before the damaged offset. An `at` beyond the end of the file, and an unknown store, are `ApiError::Unsupported`.

## Change Notes

New module. Request text never becomes a file path: the store is matched against discovered stores.
