#!/usr/bin/env bash
# Boot the app offscreen, drive a full ear-training session, assert state,
# and save real rendered screenshots. No human interaction or permissions needed.
set -euo pipefail
cd "$(dirname "$0")/.."
exec cargo run --features sim -- --sim "${1:-sim-out}"
