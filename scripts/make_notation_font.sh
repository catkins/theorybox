#!/usr/bin/env bash
# Regenerates assets/fonts/TheoryBoxNotation.otf from Bravura.otf.
# Needs fonttools: python3 -m venv /tmp/fontenv && /tmp/fontenv/bin/pip install fonttools
set -euo pipefail
cd "$(dirname "$0")/.."
PYTHON="${PYTHON:-python3}"
"$PYTHON" scripts/prepare_notation_font.py
