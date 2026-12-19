# Working on Lichtwerk

Lichtwerk is a self-hosted NAS gallery. Rust owns the API, scanner, and preview worker. PostgreSQL holds the catalog and job queue. The Rust web service serves the compiled Svelte application.

## Find the code

- `crates/gallery/src/main.rs` configures the `web`, `indexer`, and `worker` roles.
- `crates/gallery/src/catalog.rs` owns queries, pagination, tags, and assignments. Database migrations live in `crates/gallery/migrations/`.
- `crates/gallery/src/scan.rs` owns source validation, scan recovery, and file reconciliation.
- `crates/gallery/src/media.rs` owns preview jobs, preview versions, and the cache.
- `crates/gallery/src/http.rs` owns authentication, API responses, and original-file streaming.
- `web/src/` contains the Svelte interface. Put UI copy and accessibility labels in `web/src/locales/en.js`. Write documentation and operator diagnostics in English.

## Preserve these behaviors

- Keep originals read-only in the deployed stack. Use generated fixtures and a disposable database for testing, since the outage test renames the source marker and updates a file timestamp.
- Mark unseen files missing only after a complete scan of the same source. Preserve existing catalog entries and assignments when a scan fails or the source disappears.
- Preserve manual assignments when a file changes at the same path. Album and media assignments are independent. Combined tag filters match all selected tags.
- Keep media queries bounded and cursor-paginated. Version previews independently from their storage location so an outdated preview cannot serve a changed file.
- Add forward SQL migrations once a schema has been deployed to a persistent catalog. The unreleased initial schema is consolidated in `0001_init.sql`.

## Verification

Use the change-to-check table and the isolated run instructions in [the development harness guide](docs/development-harness.md). Report the checks that ran and any environmental blockers. Run the synthetic catalog benchmark separately for changes that affect query plans or indexing.
