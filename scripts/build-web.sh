#!/usr/bin/env bash
# Build the release wasm and assemble a deployable static site in site/.
set -euo pipefail
cd "$(dirname "$0")/.."

SHA="${KORONA_GIT_SHA:-$(git rev-parse --short HEAD 2>/dev/null || echo dev)}"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
export KORONA_GIT_SHA="$SHA"

cargo build --release --target wasm32-unknown-unknown
WASM=target/wasm32-unknown-unknown/release/korona.wasm

rm -rf site
mkdir -p site
if command -v wasm-opt >/dev/null 2>&1; then
  wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext --enable-mutable-globals \
    "$WASM" -o site/korona.wasm
else
  cp "$WASM" site/korona.wasm
fi
cp web/mq_js_bundle.js web/newborg-settings.js web/newborg-settings.css web/korona-online.js site/
sed -e "s/__VERSION__/$VERSION/g" -e "s/__SHA__/$SHA/g" web/index.html > site/index.html
touch site/.nojekyll

RAW=$(wc -c < site/korona.wasm | tr -d ' ')
GZ=$(gzip -9 -c site/korona.wasm | wc -c | tr -d ' ')
echo "site/ ready: v$VERSION ($SHA) wasm ${RAW} bytes raw, ${GZ} bytes gzip"
if [ "$GZ" -gt 266240 ]; then
  echo "wasm gzip $GZ exceeds 260 KiB budget"
  exit 1
fi
