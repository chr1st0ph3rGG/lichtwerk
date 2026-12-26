# Working on lichtwerk

lichtwerk is a self-hosted media gallery. Rust owns the API, scanner, and preview worker. PostgreSQL holds the catalog and job queue. The Rust web service serves the compiled Svelte application.

## Find the code

- `Cargo.toml` and `crates/gallery/Cargo.toml` define the Cargo workspace, crate layout, and declared Rust dependencies.
- `crates/gallery/src/main.rs` configures the `web`, `indexer`, and `worker` roles.
- `crates/gallery/src/catalog/` owns catalog queries and pagination. The `media`, `albums`, `directory`, and `labels` modules cover media listings, album listings, the tag directory, and tag assignments. Database migrations live in `crates/gallery/migrations/`.
- `crates/gallery/src/filename.rs` owns number-aware filename sort keys.
- `crates/gallery/src/tag_media.rs` owns tag covers and manual tag gallery ordering.
- `crates/gallery/src/scan.rs` owns scan scheduling, recovery, and traversal. `crates/gallery/src/scan/source.rs` owns source and mount validation.
- `crates/gallery/src/media.rs` owns preview jobs, preview versions, and the cache.
- `crates/gallery/src/auth.rs` owns login, logout, and session validation.
- `crates/gallery/src/http.rs` owns routing, API responses, and original-file streaming.
- `web/src/` contains the Svelte interface. Put UI copy and accessibility labels in `web/src/locales/en.js`. Write documentation and operator diagnostics in English.
- `docs/superpowers/specs/2026-12-18-lichtwerk-design.md` documents the system architecture and design decisions.

## Engineering rules

- Inspect the existing Cargo workspace, crate manifests, and module structure before making changes so new code fits the current layout and responsibilities.
- Respect existing architectural decisions: keep the single Rust workspace binary with `web`, `indexer`, and `worker` roles, PostgreSQL for the catalog and job queue, Axum/Tokio/SQLx on the backend, same-origin Svelte/Vite frontend serving, and libvips plus FFmpeg/ffprobe for media processing.
- Prefer the established solution for well-known problems (pagination, auth/session, caching, concurrency, SQL patterns, API shape, UI mechanisms) and follow existing library, framework, and repository conventions before inventing a custom mechanism. A special case is acceptable only when the standard approach truly does not fit, and its reason and rejected standard alternative must be documented.
- Record the reasoning behind non-trivial design choices: the problem, the established approach considered, the chosen approach, why alternatives were rejected, and the behavior or trade-offs. Keep the note in a design document under `docs/superpowers/specs/` or beside the owning module when no separate design note fits. Avoid clever bespoke mechanisms and unexplained special cases.
- Do not invent APIs, routes, schema objects, or dependencies. Verify existing modules, migrations, `Cargo.toml`, `Cargo.lock`, and `web/package.json` before using or changing them, and keep `--locked` builds intact unless a dependency update is explicitly required.
- Avoid unnecessary `.clone()`, `.unwrap()`, and `unsafe` code. Prefer borrowing, `?` with context, or explicit fallback handling over panicking calls, and do not introduce `unsafe` without a clear, documented justification.

## Keep errors typed across module boundaries

- Never encode a domain failure as a string (`sqlx::Error::Protocol("…")`) or select behavior by comparing an error message. A typo bypasses the match and silently degrades the response.
- Define a typed error enum in the module that owns the failure (`catalog::PageError`, `catalog::LabelError`) with a `Database(sqlx::Error)` pass-through variant and one variant per domain condition. Match its variants in `http.rs` and map them to status, code, and message there.
- Translate schema details such as constraint names into the typed error in the catalog module that executes the statement, not in `http.rs`. The HTTP layer must not depend on table or constraint names.
- Test each mapped variant at the conversion boundary and cover API write paths that can trigger it with an endpoint test.

## Write meaningful tests

- Tests exist to catch regressions: each test must assert observable behavior — returned values, persisted rows, HTTP status/headers/body, files on disk, or captured events. Do not add assertion-free tests, struct-constructibility checks, tautologies on single-return functions, or assertions on generated SQL text.
- Create the precondition a test claims to cover and assert the postcondition. A stale-lease test creates the preview row and shows it stayed unchanged; a logging test captures tracing events; a maintenance or retry test asserts the files and rows it changed.
- Do not change production code, signatures, error types, or formatting only to raise a coverage metric. Never reshuffle expressions, move `?` handling, or add `#[rustfmt::skip]` one-liners so uncovered error branches land on covered lines. Test real behavior; when a boundary is unreachable, extract a small helper and test it with injected input, or leave it uncovered and say so.
- Keep tests deterministic and self-contained: no `yield_now` races, sleeps, filesystem-order assumptions, or copied production constants; use signals or barriers, isolate with fixtures, and import exported constants.
- Name tests for what they assert. Report coverage claims per file and method (behavior test versus code movement); line coverage is not branch coverage.

## Preserve these behaviors

- Keep originals read-only in the deployed stack. Use generated fixtures and a disposable database for testing, since the outage test temporarily replaces the fixture directory and updates a file timestamp.
- Mark unseen files missing only after a complete scan of the same source. Preserve existing catalog entries and assignments when a scan fails or the source disappears.
- Preserve manual assignments when a file changes at the same path. Album and media assignments are independent. Combined tag filters match all selected tags.
- Keep media queries bounded and cursor-paginated. Version previews independently from their storage location so an outdated preview cannot serve a changed file.
- Add forward SQL migrations once a schema has been deployed to a persistent catalog. Never edit existing migration files, including `0001_init.sql`, because deployed databases and sqlx verify their checksums.

- Use storage-neutral terms such as media library, media source, and source directory in documentation and user-facing text. Mention specific storage types when their behavior matters.

- Keep application configuration and credentials in `.env.example`. Define Docker settings such as images, published ports, container users, and host bind mount paths directly in Compose.

## Issue completion

Before marking an issue done or requesting final review, compare the final diff with the issue's acceptance criteria and check both documentation and the development harness.

- Update the relevant README or guides when behavior, configuration, or operating instructions change. Keep the protected `AGENTS.md` unchanged during routine issue completion.
- Update the automated checks, fixtures, or CI steps that cover the changed behavior. Add regression coverage when existing checks would miss a recurrence. Update [the development harness guide](docs/development-harness.md) when commands, prerequisites, coverage, or expected results change.
- Include these updates in the same pull request as the implementation. Record what changed for documentation and for the harness in the [pull request template](.github/pull_request_template.md). For either area that needs no update, explain why the existing guidance or checks still apply.
- Run the applicable checks and record their results in the pull request. Use the issue-closing keyword for a completed issue so GitHub closes it when the pull request merges into the default branch. Keep notes about checks that could not run locally out of the pull request description; report local environment limitations to the operator separately.

## Verification

Verify Rust changes with `cargo fmt --all -- --check`, `cargo check --locked --workspace --all-targets`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace`. Use the change-to-check table and the isolated run instructions in [the development harness guide](docs/development-harness.md). Record the checks that ran and their results in the pull request. Report local environment blockers to the operator separately; do not put messages about checks that could not run locally in the pull request description. Run the synthetic catalog benchmark separately for changes that affect query plans or indexing.

Verify Svelte frontend changes with `npm ci --prefix web`, `npm run lint --prefix web`, `npm run format:check --prefix web`, `npm run check --prefix web`, `npm run test:coverage --prefix web`, and `npm run build --prefix web`. CI requires at least 90% frontend line coverage, matching the Rust line gate.
