# Development harness

The harness runs against a generated three-file library and a fresh PostgreSQL 17 cluster. It exercises the same Rust entry points configured in `compose.yaml`. The native run is the functional check. Use the Docker build and Compose checks when changing packaging or deployment.

## Choose checks by change

| Change | Checks and expected results |
| --- | --- |
| Rust code | `cargo fmt --all -- --check`, `cargo check --locked --workspace --all-targets`, `cargo clippy --locked --workspace --all-targets -- -D warnings`, and `cargo test --locked --workspace` succeed. Run the functional harness for behavior changes. |
| Svelte or UI copy | `npm ci --prefix web` and `npm run build --prefix web` succeed. The Chromium check covers English login and error copy, thumbnails, tags, shared albums, dialogs, mobile navigation, and the video player. |
| Import, assignments, storage, or serving media | The functional harness covers a fresh import, album and media assignment independence, tag intersection, cursor pagination, HTTP byte ranges, repeat scans, a missing source marker, and preview invalidation after file replacement. |
| Catalog SQL, indexes, or pagination | Run the functional harness and the separate scale profile. Compare results with the same fixture, database settings, build profile, and hardware. |
| Dockerfile, Compose, or environment variables | Validate the rendered Compose configuration and build the image. Start the stack with disposable bind mounts to verify changes to entry points, permissions, or service startup. |

## Prerequisites

- Rust 1.93 with `rustfmt` and `clippy`, plus Node.js 22 and npm. These major versions match the Docker build.
- PostgreSQL 17 server tools (`initdb`, `pg_ctl`, `postgres`) and the `pg_trgm` extension. The scale profile also needs `psql`.
- Python 3.8 or newer, Bash, curl, FFmpeg with `libx264`, ffprobe, `vipsthumbnail` from libvips tools, and Chromium.
- A non-root user for the native PostgreSQL cluster. Choose unused loopback ports for parallel runs.

## Run locally or in CI

From the repository root, run the Bash block below. It exits nonzero if a build or check fails, stops its processes on exit, and keeps artifacts in the printed run directory. Set `HARNESS_WORK_ROOT` to an existing writable directory to collect the service and test logs in CI. Use separate checkouts and ports for parallel jobs because the build writes to the working tree. This run uses synthetic files and test-only credentials.

```bash
(
  set -euo pipefail

  npm ci --prefix web
  npm run build --prefix web
  cargo fmt --all -- --check
  cargo check --locked --workspace --all-targets
  cargo clippy --locked --workspace --all-targets -- -D warnings
  cargo test --locked --workspace
  cargo build --locked --workspace

  profile=${HARNESS_PROFILE:-functional}
  case "$profile" in
    functional|scale) ;;
    *) printf 'Unknown harness profile %s\n' "$profile" >&2; exit 2 ;;
  esac

  pg_bin=${PG_BIN:-$(pg_config --bindir)}
  run_dir=$(mktemp -d "${HARNESS_WORK_ROOT:-${TMPDIR:-/tmp}}/lichtwerk-harness.XXXXXX")
  printf 'Harness artifacts: %s\n' "$run_dir"
  db_port=${HARNESS_DB_PORT:-55432}
  web_port=${HARNESS_WEB_PORT:-3102}
  binary="${CARGO_TARGET_DIR:-target}/debug/lichtwerk"
  pids=()

  cleanup() {
    if (( ${#pids[@]} )); then
      kill "${pids[@]}" 2>/dev/null || true
      wait "${pids[@]}" 2>/dev/null || true
    fi
    if [[ -f "$run_dir/db/postmaster.pid" ]]; then
      "$pg_bin/pg_ctl" -D "$run_dir/db" -m fast -w stop || true
    fi
  }
  trap cleanup EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM

  printf '%s\n' 'test-only-db-password' > "$run_dir/db-password"
  "$pg_bin/initdb" -D "$run_dir/db" -U gallery --encoding=UTF8 --no-locale \
    --auth-local=trust --auth-host=scram-sha-256 --pwfile="$run_dir/db-password" \
    > "$run_dir/initdb.log" 2>&1
  "$pg_bin/pg_ctl" -D "$run_dir/db" -l "$run_dir/postgres.log" -w \
    -o "-h 127.0.0.1 -p $db_port -c unix_socket_directories=''" start

  if [[ "$profile" == functional ]]; then
    sh tests/fixture.sh "$run_dir/media"
  else
    mkdir "$run_dir/media"
  fi
  mkdir "$run_dir/previews"

  export DATABASE_URL="postgres://gallery:test-only-db-password@127.0.0.1:$db_port/postgres"
  export GALLERY_SOURCE="$run_dir/media" GALLERY_SOURCE_ID=fixture-nas
  export GALLERY_CACHE="$run_dir/previews" GALLERY_WEB="$PWD/web/dist"
  export GALLERY_BIND="127.0.0.1:$web_port" GALLERY_SCAN_SECONDS=0
  export GALLERY_ADMIN_PASSWORD=test-only-gallery-password GALLERY_SECURE_COOKIE=false
  export TEST_URL="http://127.0.0.1:$web_port" TEST_PASSWORD="$GALLERY_ADMIN_PASSWORD"
  export RUST_LOG=lichtwerk=info

  "$binary" web > "$run_dir/web.log" 2>&1 &
  pids+=("$!")
  ready=false
  for (( attempt=0; attempt<60; attempt++ )); do
    if [[ $(curl -s -o /dev/null -w '%{http_code}' --max-time 1 "$TEST_URL/health") == 204 ]]; then
      ready=true
      break
    fi
    sleep 1
  done
  if [[ "$ready" != true ]]; then
    tail -n 40 "$run_dir/web.log" "$run_dir/postgres.log" >&2
    exit 1
  fi

  if [[ "$profile" == scale ]]; then
    "$pg_bin/psql" -X -v ON_ERROR_STOP=1 -v media_rows="${HARNESS_SCALE_ROWS:-2000000}" "$DATABASE_URL" -f tests/scale.sql \
      > "$run_dir/seed.log" 2>&1
    python3 tests/scale.py 2>&1 | tee "$run_dir/scale.log"
  else
    "$binary" indexer > "$run_dir/indexer.log" 2>&1 &
    pids+=("$!")
    "$binary" worker > "$run_dir/worker.log" 2>&1 &
    pids+=("$!")

    TEST_FIXTURE="$run_dir/media" python3 tests/smoke.py 2>&1 | tee "$run_dir/smoke.log"

    npm install --prefix "$run_dir/browser" --no-save --no-audit --no-fund playwright-core@1.66.1
    cp tests/browser.mjs "$run_dir/browser/browser.mjs"
    CHROMIUM="${CHROMIUM:-$(command -v chromium)}" \
      node "$run_dir/browser/browser.mjs" 2>&1 | tee "$run_dir/browser.log"
  fi
)
```

Set `PG_BIN` if `pg_config` points to another PostgreSQL version. Set `CHROMIUM` to a browser executable if its command is named differently. The browser test requires the person-to-album assignment created by the smoke test, so keep that order on each fresh run. The unauthenticated `/health` route returns HTTP 204 once the web service is listening. The smoke test checks that the indexer and worker can do useful work.

## Scale profile

Set `HARNESS_PROFILE=scale` before running the same block. It creates a new database, applies the migrations through the web service, and seeds two million rows before sending authenticated HTTP requests. Set `HARNESS_SCALE_ROWS=100000` for a smaller rehearsal of the seed and query paths. It leaves the scanner and worker stopped. The seed changes table persistence and builds indexes, so it belongs in the disposable cluster created by the block.

Keep the run directory if the benchmark fails. Compare the median and p95 in `scale.log` and record hardware, PostgreSQL version, Rust build profile, and dataset size. The benchmark measures catalog requests. Real NAS scan throughput and preview I/O need a separate measurement.

## Docker and Compose checks

The following commands validate the example configuration and build a test image.

```bash
GALLERY_ADMIN_PASSWORD=test-only-gallery-password \
GALLERY_DB_PASSWORD=test-only-db-password \
  docker compose --env-file .env.example config --quiet
docker build --tag lichtwerk:harness .
```

For a runtime check, create a separate Compose project and a test-only environment file based on `.env.example`. Set `GALLERY_NAS_PATH` to a generated fixture directory and `GALLERY_DB_PATH` and `GALLERY_CACHE_PATH` to empty, writable host directories. Use `GALLERY_SOURCE_ID=fixture-nas`, an unused `GALLERY_PORT`, and `GALLERY_SCAN_SECONDS=0`. Run `docker compose -p <test-project> --env-file <test-env> up -d --build` and run the same API and browser checks against that port. The template uses the image tag `lichtwerk:local` across projects. Build on a separate daemon when a production stack on that daemon uses the same tag.

## Diagnose failed runs

- For startup failures, check `initdb.log`, `postgres.log`, and `web.log`. Verify PostgreSQL 17, availability of `pg_trgm`, and the selected ports.
- For an empty gallery or a scan failure, check `indexer.log`, the source path, and the marker contents. The fixture writes `fixture-nas` to the marker.
- For missing previews, check `worker.log`, the cache directory permissions, and the availability of `vipsthumbnail`, FFmpeg, and ffprobe.
- For browser failures, check `browser.log` and confirm that the smoke test finished first. Keep each run local to the test environment.
