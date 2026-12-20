#!/usr/bin/env bash
(
  set -euo pipefail

  npm ci --prefix web
  npm run build --prefix web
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
  if [[ "$db_port" == auto ]]; then
    db_port=$(python3 - <<'PORT'
import socket
with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as listener:
    listener.bind(("127.0.0.1", 0))
    print(listener.getsockname()[1])
PORT
    )
  fi
  "$pg_bin/pg_ctl" -D "$run_dir/db" -l "$run_dir/postgres.log" -w \
    -o "-h 127.0.0.1 -p $db_port -c unix_socket_directories=''" start

  if [[ "$profile" == functional ]]; then
    sh tests/fixture.sh "$run_dir/media"
  else
    mkdir "$run_dir/media"
  fi
  mkdir "$run_dir/previews"

  export DATABASE_URL="postgres://gallery:test-only-db-password@127.0.0.1:$db_port/postgres"
  export GALLERY_SOURCE="$run_dir/media" GALLERY_SOURCE_ID=fixture-library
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
