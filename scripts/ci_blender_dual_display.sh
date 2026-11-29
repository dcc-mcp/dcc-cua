#!/usr/bin/env bash
# The pinned Blender executable is shared with the existing workflow suite.
set -euo pipefail
[[ "$RUNNER_OS" == "Linux" ]] || exit 2
python -B scripts/blender_dual_display.py \
  --binary target/release/dcc-cua \
  --blender "$1" \
  --output "$RUNNER_TEMP/blender-dual-display.json"
