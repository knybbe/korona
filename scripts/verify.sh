#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

cargo test
cargo clippy
./scripts/build-web.sh
