#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo test
cargo clippy
./scripts/build-web.sh

# E2E=1 also runs the Playwright suites against this checkout's site/ (compact summary).
if [ "${E2E:-0}" = "1" ]; then
  out="${E2E_OUT:-$(mktemp -d)}"
  fail=0
  for t in font-contrast login-paste ai-levels e2e-gate ortho-view push-cancel tabletop-mode unified-flow v0118-verify multiplayer-online settings-short-phone; do
    if [ "$t" = settings-short-phone ] && [ -z "${CITY_BAKE_ACCESS_CODE:-}" ]; then
      echo "SKIP $t (CITY_BAKE_ACCESS_CODE unset)"
      continue
    fi
    if SITE_DIR="$PWD/site" OUT_DIR="$out/$t" node "tests/$t.mjs" >"$out/$t.log" 2>&1; then
      echo "PASS $t"
    else
      echo "FAIL $t ($out/$t.log)"
      fail=1
    fi
  done
  exit "$fail"
fi
