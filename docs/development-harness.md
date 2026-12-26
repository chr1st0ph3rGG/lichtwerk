# Development harness

The harness runs against a generated three-file library and a fresh PostgreSQL 17 cluster. It exercises the same Rust entry points configured in `compose.yaml`. The native run is the functional check. Use the Docker build and Compose checks when changing packaging or deployment.

## Land changes through a pull request

Never commit or push directly to `main`. Every change, including documentation and small fixes, starts on a short-lived branch and merges through a pull request, so the checks run on the change before it reaches the default branch.

1. Start from the latest `main` and create a branch named after the change, such as `fix/scan-recovery`.
2. Commit with a conventional message and push the branch.
3. Open a pull request and complete the [pull request checklist](../.github/pull_request_template.md). When the pull request completes an issue, add `Closes #<issue number>` to its description. CI runs the same checks for every pull request.
4. Merge once the applicable checks pass and the issue completion criteria below are met, then delete the branch.

The `main` branch requires a pull request before merging, including for administrators, and rejects direct pushes and force pushes. A merged pull request triggers the Publish workflow on `main`. Publishing validates the actual merged Git tree before uploading Docker images.

## Complete an issue

Before final review, check the finished change against the issue's acceptance criteria. Update affected documentation and harness checks in the same pull request.

- **Documentation.** Review the README and relevant guides for changes to behavior, configuration, or operations. Keep the protected `AGENTS.md` unchanged during routine issue completion.
- **Harness.** Use the table below to find the checks that cover the change. Update assertions, fixtures, or CI steps when their expectations or setup change. For example, a change to media serving can require updated assertions in `tests/smoke.py`. Update this guide if check commands, prerequisites, coverage, or expected results change.
- **Verification.** List the checks that ran and their results in the pull request. If the documentation or harness needs no edit, give a separate reason for each area in the pull request so reviewers can verify it against the diff. Keep notes about checks that could not run locally out of the pull request description; report local environment limitations to the operator separately.

## Established solutions and decision records

For well-known problems, start with the established approach and the existing stack's conventions: standard keyset pagination (for example value-encoded cursors carrying the sort-key tuple), library or framework mechanisms before custom ones, and existing repository patterns before new abstractions. A custom mechanism needs a concrete constraint that rules out the standard approach.

Whenever a feature, fix, or refactor chooses a non-trivial design — including any deviation from the standard solution — document why in the same pull request. Record the problem, the standard approach considered, the chosen approach, why alternatives were rejected, and the behavior or compatibility trade-offs. Put the note in `docs/superpowers/specs/` (or beside the owning module when a separate design note is not warranted) and link it from the pull request. Code comments explain non-obvious local mechanics; they do not replace the decision note. Do not present bespoke behavior such as a custom cursor protocol, sentinel values, or duplicated policy as an implementation detail without calling out the decision.

## Choose checks by change

| Change | Checks and expected results |
| --- | --- |
| Rust code | `cargo fmt --all -- --check`, `cargo check --locked --workspace --all-targets`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace` succeed. Run the functional harness for behavior changes. |
| Svelte or UI copy | `npm ci --prefix web`, `npm run lint --prefix web`, `npm run format:check --prefix web`, `npm run check --prefix web`, `npm test --prefix web`, `npm run test:coverage --prefix web`, and `npm run build --prefix web` succeed. The Chromium check covers English login and error copy, thumbnails, tags, site overviews, concrete album links, dialogs, mobile navigation, the video player, native browser history restoration, and URL routing (an album link survives a reload), including matching album, video, and photo card layout and hover states in People views and album detail, and preview encoding on the Media source page and its progress bars. Vitest also covers concrete album cards and routes, gallery filters and cursors, preview progress polling and visibility, cache clearing, environment overrides, and binary storage formatting. |
| Import, assignments, storage, or serving media | The functional harness covers initial setup before the first import, album and media assignment independence, tag intersection, cursor pagination, HTTP byte ranges, repeat scans, a replaced media directory, preview invalidation after file replacement, background album preview generation, and concrete album ordering, cover, tag, and media queries. It also checks atomic batch tagging and selection across pages. Rust integration tests cover preview progress counts, outdated and evicted previews, queued and failed jobs, and updated default encoding settings. |
| Catalog SQL, indexes, or pagination | Run the functional harness and the separate scale profile. Compare results with the same fixture, database settings, build profile, and hardware. |
| Dockerfile, Compose, or environment variables | Validate the rendered Compose configuration and build the image. Start the stack with disposable bind mounts to verify changes to entry points, permissions, or service startup. |

## Prerequisites

- Rust 1.93 with `rustfmt` and `clippy`, plus Node.js 22 and npm. These major versions match the Docker build.
- PostgreSQL 17 server tools (`initdb`, `pg_ctl`, `postgres`) and the `pg_trgm` extension. The scale profile also needs `psql`.
- Python 3.8 or newer, Bash, curl, FFmpeg with `libx264`, `libwebp`, and `libaom-av1`, ffprobe, `vipsthumbnail` from libvips tools with AVIF encoding (Debian's `libheif-plugin-aomenc`), and Chromium.
- Linux with procfs mounted at `/proc` and a non-root user for the native PostgreSQL cluster. Choose unused loopback ports for parallel runs.

## Run locally or in CI

GitHub Actions runs [CI](../.github/workflows/ci.yml) for pull requests, merge groups, and manual runs. The test job checks Rust formatting and unit tests, then runs the functional harness with PostgreSQL 17 and Chrome. A separate frontend job runs ESLint, Prettier checks, the type check, and Vitest with the coverage gate. Another job validates Compose and builds a local Docker image. These checks use disposable inputs. Native package setup uses bounded APT network timeouts and separate step timeouts for repository configuration and installation; a package failure fails CI instead of consuming the entire test-job timeout. The workflow exposes a stable required status check named `CI passed`.

[Publish](../.github/workflows/publish.yml) calls the same CI workflow when a push reaches main or a version tag. Both merge-group CI and push-triggered Publish may reuse a recently completed, successful same-repository PR or merge-group validation only if all three checks and the exact Git tree marker succeeded. A merge group containing additional changes still runs all checks whenever its combined tree has no matching validation. Fork runs, different trees, missing evidence, and API errors cause full validation instead. Manual runs always validate from scratch. Code scanning remains independently managed by GitHub.

For parallel PRs, require `CI passed` on main and allow auto-merge. If a native merge queue is available, require it; otherwise leave the up-to-date branch requirement disabled if post-merge validation before publishing is acceptable. Without a queue, cross-PR incompatibilities may still reach main, but will not be published. Run `python3 -m unittest discover -s .github/scripts -v` when changing the validation reuse logic.

From the repository root, run the following commands as a non-root user. The harness stops its processes on exit and keeps logs in the printed directory. Set `HARNESS_WORK_ROOT` to an existing writable directory to collect artifacts. Use separate checkouts and ports for parallel runs.

```bash
cargo fmt --all -- --check
cargo check --locked --workspace --all-targets
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
bash tests/harness.sh
```

Set `PG_BIN` if `pg_config` points to another PostgreSQL version. Set `HARNESS_DB_PORT=auto` to select a free loopback port as CI does. Set `CHROMIUM` to a browser executable if its command is not named differently. The browser test requires the person-to-album and site-tag assignments created by the smoke test, so keep that order on each fresh run. The unauthenticated `/health` route returns HTTP 204 when PostgreSQL answers and HTTP 503 on a database error or timeout. The smoke test checks the security response headers and that the indexer and worker can do useful work.

When a local environment lacks a prerequisite or cannot run a check, report that limitation to the operator outside the pull request. List only the checks that ran and their outcomes in the pull request description; CI reports the remaining checks on the pull request.

## Meaningful tests

Coverage gates are a floor, not a goal. The 90% thresholds surface untested risk; reaching or approaching them does not justify reshaping production code for the line metric.

A new or changed test must:

- assert an externally visible result: response status/headers/body, exact ordered IDs and `next` cursors, persisted database rows, files on disk, or captured log events;
- build the state it claims to test (the row, lock, profile, or file exists) and assert the state afterwards — unchanged for ignore paths, changed for action paths;
- inject failures rather than editing production code to manufacture a branch: pass an error-producing `io::Result`, profile, or config value into the smallest helper that owns the decision;
- stay deterministic: no `yield_now` races, sleeps, directory-order assumptions, or magic constants copied from production code; use notifications or barriers, fixtures, and exported constants.

Do not add a test whose only purpose is to execute lines. Delete struct-constructibility checks, trivial `From` conversions, tautological `assert!(func(...).await?)` on functions with a single exit, and SQL-text substring checks. A test name must match its assertion: do not claim logging, retry, or race behavior unless the test asserts it (capture a tracing subscriber for log claims).

### Coverage claims and code movement

- Never reshape production formatting or control flow solely so an unexecuted error arm lands on a covered line and disappears from the report. This includes `#[rustfmt::skip]` one-liners, split `let` bindings around `?`, replaced `match`/filter forms, `try_join!` destructuring, and signature changes made for coverage. The line number rises while the branch stays untested.
- Cover real error paths through seams or helper tests. If an arm cannot be reached from tests (for example a Lua allocation or runtime setup failure), keep normal formatting, report it as uncovered, and accept a line percentage below 100% instead of hiding it.
- Report coverage scope and method in the pull request: the exact target files, and for each whether the number comes from new behavior tests, existing tests, or code movement. State that line coverage is not branch coverage.
- Use `cargo llvm-cov --branch` when branch assurance is the goal (the flag is marked unstable in cargo-llvm-cov). Phantom closing-brace regions from long-lived loops are a known reporting limitation, not a reason to edit formatting.

## Typed errors across layers

Domain failures cross module boundaries as typed values, not as strings. Encode a condition as a variant of the module's error enum (for example `catalog::LabelError`) with a `Database(sqlx::Error)` pass-through variant, and map it to status, code, and message in `http.rs`. Do not create `sqlx::Error::Protocol("…")` for a domain condition or compare an error message; a typo must not turn a 400 into a 500. Translate schema details — including foreign-key constraint names — where the statement runs in the catalog module, so the HTTP layer never depends on table or constraint names.

Cover each new variant with a conversion test asserting status, code, and message, and cover API writes that can raise it with an endpoint test.

## Test shape and unit-testability

The suite is integration-heavy by design. Stored tag counters and their triggers, the `cover_priority` expression, and the set-based catalog queries live in PostgreSQL, so `#[sqlx::test]` integration tests cover them; they stay and need a disposable database. Several frontend tests mount components or the whole application with a mocked `fetch`.

The direction is toward more unit-testability where the logic is pure:

- Decision logic that can be a pure function belongs in Rust or frontend JavaScript with database-free unit tests: an inline `#[cfg(test)] mod tests` next to the Rust module, or a direct Vitest `.test.js` file importing the module. `cargo test --locked --workspace` and `npm test --prefix web` run them without PostgreSQL, a browser, or FFmpeg.
- SQL, triggers, and set-based queries are for database behavior and keep integration tests. Adding decision logic there requires considering the role and recording the reason in the pull request or a design note.
- Do not add a numeric unit-to-integration ratio or replace database integration tests with mocked pools. The line coverage gates stay a floor, not a target.

## Rust tests and coverage

Run `cargo test --locked --workspace` for the database-free unit tests. To include integration tests, point `DATABASE_URL` at a disposable PostgreSQL 17 server with permission to create databases and install pg_trgm. SQLx creates an isolated database per test and applies the gallery migrations, starting with the consolidated `0001_init.sql` baseline. Use a fresh database rather than one containing the retired migration history. The integration tests use generated files in temporary directories. The preview worker tests require FFmpeg, ffprobe, and vipsthumbnail on PATH. The integration suite includes Lua scan plugin ordering, namespace-aware classification fallback, plugin-only import mode (including empty plugin results, multiple plugins, imports without configured plugins, and rebuilds), catalog rebuilds, manual assignment preservation, source outage recovery, and concrete site album isolation.

```bash
cargo test --locked --workspace --features postgres-tests
cargo clippy --locked --workspace --all-targets --features postgres-tests -- -D warnings
```

CI uses PostgreSQL 17 Alpine for these tests. With `cargo-llvm-cov`, `cargo-nextest`, and the Rust `llvm-tools-preview` component installed, run the following command against the same disposable server. CI uses the `ci` nextest profile to produce JUnit results for the same coverage run, runs the whole suite after failures, and does not retry failed tests.

```bash
cargo llvm-cov nextest --profile ci --locked --workspace --features postgres-tests --ignore-filename-regex 'integration[./]' --html
```

Open `target/llvm-cov/html/index.html` locally or download the `rust-coverage` artifact from GitHub Actions. The workflow summary shows per-file results. CI requires at least 90% Rust line coverage. Coverage excludes the integration test files and includes inline unit tests. The Python and browser harness runs separately. The same coverage run writes `target/nextest/ci/junit.xml` for Test Analytics and exports a repository-relative LCOV report (`rust-lcov` artifact) for Codecov; no additional test run is needed.

## Compile-time checked SQL

Every static SQL statement goes through a `sqlx` macro, which verifies it
against a live schema at compile time. That verification metadata lives in the
committed `.sqlx/` directory, so builds without a reachable database — the
Docker backend stage and every CI compile step — verify from the cache instead
of connecting. After changing any SQL statement or migration, regenerate the
cache against a migrated disposable server and commit the result.

```bash
cargo sqlx prepare --workspace -- --all-targets
```

The CI coverage step sets `SQLX_OFFLINE=true` while it compiles, because the
service database carries no schema; the integration tests still connect to it
at runtime and apply the migrations per test.

## Frontend tests and coverage

Vitest runs the Svelte component tests with jsdom. The tests replace API responses and browser layout observers. The Chromium harness exercises the application with the real services.

```bash
npm ci --prefix web
npm run lint --prefix web
npm run format:check --prefix web
npm test --prefix web
npm run test:coverage --prefix web
```

The frontend regression suite checks that thumbnails and covers survive viewport changes and remounts, that the in-memory cache is bounded and invalidated, that outdated responses are not retained, and that album, video, and photo cards share the same card shell, duration badge, and photo icon without individual photo counters. The API integration suite checks private ETag revalidation of uploaded and automatic covers and requires authentication even for conditional requests. The scan and assignment tests verify that named album, People, and Site covers are promoted when the catalog changes, before a subsequent cover read.

Catalog regression checks verify person-filtered album lists for derived and direct labels in both directions, deduplication, Site isolation, and exclusion of albums after their last available photo disappears. They also verify stored counters during manual and bulk changes, migration backfill, availability changes and restoration, site reassignment, tag deletion, interrupted-scan pending recovery, batched draining, and catalog rebuilds. Site directory counts and People album counts follow the same availability rule.

ESLint reads `web/eslint.config.js` and applies the JavaScript and Svelte recommended rules. Prettier reads `web/.prettierrc.json` with `prettier-plugin-svelte`; run `npm run format --prefix web` to rewrite files in place. CI runs both the lint and format check in the frontend job before the type check.

Open `web/coverage/index.html` for the local HTML report. GitHub Actions posts the totals in the workflow summary and uploads the HTML report as the `frontend-coverage` artifact. The frontend report covers all JavaScript and Svelte files under `web/src` except `src/main.js`, which only applies the theme and mounts the application root. CI requires at least 90% frontend line coverage, matching the Rust line gate. The [meaningful-test rules](#meaningful-tests) apply equally here: assert rendered output, user-visible state, or persisted data, and do not reshape components or add coverage ignores only to raise the number. The Vitest LCOV reporter also produces `web/coverage/lcov.info`; CI normalizes the source paths and uploads the `frontend-lcov` artifact. CI adds the JUnit reporter to the existing coverage command (`npm run test:coverage --prefix web -- --reporter=default --reporter=junit --outputFile.junit=./test-results.junit.xml`) so the same test run writes `web/test-results.junit.xml` without a second execution.

Independent Codecov matrix jobs upload the two LCOV reports using GitHub OIDC (no upload secret). They report under the `rust` and `frontend` flags on same-repository pull requests and on main. If Publish reuses an identical verified tree, it looks for available, unexpired artifacts in eligible verified runs independently for each flag and uploads them for the current main commit. Missing artifacts produce a warning, not a required-check failure; a manual CI run on that commit can regenerate them. Separate LCOV export, path normalization, artifact storage and hosted upload steps do not block `CI passed`. Fork PRs and merge-group runs still produce local coverage artifacts and enforce both coverage thresholds; they do not upload directly to Codecov. Install the [Codecov GitHub App](https://github.com/apps/codecov) for this repository and enable it in [Codecov](https://app.codecov.io/gh/lichtwerk-gallery/lichtwerk) to display results and PR feedback.

Separate Codecov Test Analytics matrix jobs upload the Rust and frontend JUnit reports under the corresponding flags using the same OIDC trust boundary. The reports are retained as `rust-junit-<attempt>` and `frontend-junit-<attempt>` artifacts for 10 days, including on test failures when a report was produced. Analytics uploads are independent of the required `CI passed` check and the LCOV uploads. Only fresh same-repository PR or main test executions are uploaded; reused validation and reports from previous workflow attempts are not replayed as new test results. As a result, main-branch analytics only include real executions on main; run CI manually on main to collect fresh results when Publish reuses PR validation. Forks and merge groups may produce local JUnit artifacts but do not upload directly. The separate Python and Chromium harness is unchanged and is not included in Test Analytics. Use the Tests tab on the [Codecov dashboard](https://app.codecov.io/gh/lichtwerk-gallery/lichtwerk) to inspect test durations and failures; PR feedback is controlled independently by `codecov.yml`.

## Scale profile

Set `HARNESS_PROFILE=scale` before running `bash tests/harness.sh`. It creates a new database, applies the migrations through the web service, and seeds two million rows before sending authenticated HTTP requests. Set `HARNESS_SCALE_ROWS=100000` for a smaller rehearsal of the seed and query paths. It leaves the scanner and worker stopped. The seed changes table persistence and builds indexes, so it belongs in the disposable cluster created by the script.

Keep the run directory if the benchmark fails. Compare the median and p95 in `scale.log` and record hardware, PostgreSQL version, Rust build profile, and dataset size. The benchmark measures catalog requests, including the Sites directory, site album listing, People directory, and the first and repeated automatic cover requests for 24 concrete albums. The cover requests measure selection and preview queuing, not rendering, because the worker is stopped. Real library scan throughput and preview I/O need a separate measurement.

## Docker and Compose checks

The following commands validate the example configuration and build a test image.

```bash
GALLERY_ADMIN_PASSWORD=test-only-gallery-password \
GALLERY_DB_PASSWORD=test-only-db-password \
  docker compose --env-file .env.example config --quiet
docker build --tag lichtwerk:harness .
```

For a runtime check, copy `compose.yaml` to `compose.test.yaml` and use a separate Compose project. In the copy, set `x-app.image` to `lichtwerk:harness`, select an unused host port, and set the media bind mount source to a generated fixture directory. Point the database bind mount at an empty host directory. The separate Compose project gets its own preview volume. In the test environment file, set `GALLERY_SCAN_SECONDS=0` and disposable credentials. Run the same API and browser checks against the test port.

```bash
docker compose -f compose.test.yaml -p lichtwerk-test --env-file .env.test up -d --pull missing
```

## Container image publishing

The Publish workflow publishes to `ghcr.io/lichtwerk-gallery/lichtwerk` after the API, frontend, and Docker checks pass (or an identical Git tree was already fully validated) on a push to `main` or a version tag such as `v0.1.0`. The GHCR build and manifest jobs use the automatically issued `GITHUB_TOKEN` with `packages: write`; no personal access token is required. The public GHCR package is linked to the repository. A manual Publish run on `main` validates and publishes; a manual CI run only validates.


The workflow publishes both Linux AMD64 and ARM64 in one image reference. A successful `main` run updates `latest` and publishes a commit SHA tag. Version tags publish the version without the leading `v`. Pull request workflows run the checks with local build output.

The independent [Trivy workflow](../.github/workflows/trivy.yml) scans the published AMD64 and ARM64 images after a successful main Publish run, daily, or on manual dispatch. The Publish job records the immutable manifest digest and source revision for that exact run; the scheduled and manual scan resolves `latest` once. For post-publish runs the read-only resolver retrieves the exact run-attempt manifest archive using the GitHub API and parses only the bounded, single JSON member in memory; it never extracts files into the workspace. The resolver validates both per-platform image revisions, and both scan jobs use digests from the same manifest. SARIF is attributed to the actual published source revision, not the current main HEAD. The Docker backend build uses version-pinned `cargo-auditable` to embed the release Rust dependency graph in the executable. Trivy retains full JSON package inventory and verifies OS and Rust package discovery even when no vulnerabilities are present; HIGH and CRITICAL findings with a non-empty fixed version are uploaded as SARIF under separate architecture categories. Each scan retains the untouched `trivy-results.json`, the full HIGH/CRITICAL `trivy-full.sarif` (including unfixed issues), the all-severity fixable subset `trivy-fixable.json`, and the uploaded `trivy-results.sarif`. The full SARIF conversion runs directly after the successful raw scan, independently of fix filtering. If filtering fails, the raw JSON and full SARIF are still retained when artifact upload succeeds; the filtered upload is skipped and the job fails. If full conversion fails, the actionable report can still be uploaded, while the job fails. The Actions job summary reports fixable and unfixed counts at every severity, including CRITICAL findings without a package fix; review those findings separately for mitigations and exposure. Nightly scans automatically surface newly available fixes in code scanning. The reporting filter and independent report steps are covered by the workflow-script unit tests (`python3 -m unittest discover -s .github/scripts -v`). Older images without embedded Rust metadata can still yield OS findings but fail the completeness check until a new auditable image is published. Vulnerability findings are informational for now; scanner, completeness or report upload errors fail the Trivy workflow without blocking merges or publishing. Resolve or scan failures are visible in Actions; daily scans cover the latest publication again.

## Catalog performance diagnostics

Open Settings > Performance diagnostics after opening a slow library page. The latest requests in that browser session show browser and server duration, the wait for a PostgreSQL connection, and the main page query duration. Run checks loads the normal first pages of Albums, People, Sites, and Media sequentially without requesting thumbnails. Sort and pagination mode are shown; search terms, media names, raw SQL, and IDs are not retained. The server duration includes additional catalog queries and response construction, while the database and pool columns cover the main list query. All data is read-only and the history is bounded in browser memory.

## Diagnose failed runs

- For startup failures, check `initdb.log`, `postgres.log`, and `web.log`. Verify PostgreSQL 17, availability of `pg_trgm`, and the selected ports.
- For an empty gallery or a scan failure, check `indexer.log`, the media paths, and the configured mounts.
- For missing previews, check `worker.log`, the cache directory permissions, and the availability of `vipsthumbnail`, FFmpeg, and ffprobe.
- For browser failures, check `browser.log` and confirm that the smoke test finished first. Keep each run local to the test environment.
