# Start a private Blender build from the official versioned release archives.
set -euo pipefail
version=5.1.1
scratch=$(mktemp -d)
case "$RUNNER_OS" in
  Linux)
    file="blender-${version}-linux-x64.tar.xz"
    sha=6f9fff89fef154ef7974d1a1c4b916ab4bc1f5618bcb48d5befee1bd0a7c7f2a
    ;;
  macOS)
    file="blender-${version}-macos-arm64.dmg"
    sha=ff6219b3aaab4d9adf548b9a32b3b31764fe740b6c741d16660c5c0f4ffe9841
    ;;
  Windows)
    file="blender-${version}-windows-x64.zip"
    sha=307123caa3bad0c1d04ec373a2f22f622c403eecb34b9c646ede104906b04ced
    ;;
  *) exit 2 ;;
esac
verify_archive() {
  (cd "$scratch" && printf '%s  %s\n' "$sha" "$file" |
    if command -v sha256sum >/dev/null; then sha256sum -c -; else shasum -a 256 -c -; fi)
}
# All sources distribute the same pinned Blender archive. Hosted runners
# sometimes receive HTTP 403 from the primary download server.
downloaded=false
for source in https://download.blender.org https://mirror.clarkson.edu/blender https://mirrors.ocf.berkeley.edu/blender; do
  if curl --fail --location --connect-timeout 10 --max-time 150 \
      "$source/release/Blender5.1/$file" -o "$scratch/$file" && verify_archive; then
    downloaded=true
    break
  fi
done
if [[ "$downloaded" != true ]]; then
  echo "No verified Blender $version archive available for $RUNNER_OS" >&2
  exit 1
fi
runner=(python -B scripts/test_blender_workflows.py)
binary=target/release/dcc-cua
case "$RUNNER_OS" in
  Linux)
    tar -xJf "$scratch/$file" -C "$scratch"
    export XDG_SESSION_TYPE=x11
    unset WAYLAND_DISPLAY
    runner=(xvfb-run -a --server-args="-screen 0 1600x1100x24 -nolisten tcp -noreset" dbus-run-session -- \
      bash -ec 'openbox >/dev/null 2>&1 &
        manager=$!
        for _ in {1..200}; do
          if ! kill -0 "$manager" 2>/dev/null; then
            echo "Openbox exited before becoming ready" >&2
            exit 1
          fi
          if wmctrl -m >/dev/null 2>&1; then
            exec "$@"
          fi
          sleep 0.1
        done
        echo "Openbox did not become ready within 20 seconds" >&2
        exit 1' -- "${runner[@]}")
    blender="$scratch/${file%.tar.xz}/blender"
    ;;
  macOS)
    hdiutil attach -readonly -nobrowse -mountpoint "$scratch/mount" "$scratch/$file"
    trap 'hdiutil detach "$scratch/mount"' EXIT
    ditto "$scratch/mount/Blender.app" "$scratch/Blender.app"
    hdiutil detach "$scratch/mount"
    trap - EXIT
    blender="$scratch/Blender.app/Contents/MacOS/Blender"
    runner+=(--window-geometry 80 160 700 420)
    ;;
  Windows)
    # Hosted Windows runners do not always ship `unzip` in their Git Bash;
    # fall back to Python's zipfile module, which the runner below requires.
    if command -v unzip >/dev/null 2>&1; then
      unzip -q "$scratch/$file" -d "$scratch"
    else
      python -B -m zipfile -e "$scratch/$file" "$scratch"
    fi
    mesa=/c/msys64/ucrt64/bin
    cp "$mesa/opengl32.dll" "$scratch/${file%.zip}/"
    export PATH="$mesa:$PATH"
    export GALLIUM_DRIVER=llvmpipe
    binary=target/release/dcc-cua.exe
    blender="$scratch/${file%.zip}/blender.exe"
    ;;
esac
runner+=(--binary "$binary" --blender "$blender")
# Each invocation owns a fresh Blender process. Collect all application
# readbacks even when one fixture fails, and keep the CI result failing.
status=0
comparison=("$blender" --background --factory-startup --disable-autoexec --python-exit-code 1
  --python plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/scripts/blender_sleeve_comparison.py --)
if "${comparison[@]}" build "$RUNNER_TEMP/blender-sleeve"; then
  "${comparison[@]}" verify "$RUNNER_TEMP/blender-sleeve" || status=$?
else
  status=$?
fi
python -B plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/scripts/run.py \
  blender --executable "$blender" --output "$RUNNER_TEMP/blender-backpacks" || status=$?
"${runner[@]}" --report "$RUNNER_TEMP/blender-workflows.json" || status=$?
"${runner[@]}" --pointer-sequence --report "$RUNNER_TEMP/blender-pointer.json" || status=$?
"${runner[@]}" --checkpoint-resume --report "$RUNNER_TEMP/blender-checkpoint.json" || status=$?
"${runner[@]}" --terminal-snapshot --report "$RUNNER_TEMP/blender-projection-full.json" || status=$?
"${runner[@]}" --terminal-snapshot --response-projection structured_only \
  --report "$RUNNER_TEMP/blender-projection-structured.json" || status=$?
"${runner[@]}" --entry task-jsonl --terminal-snapshot --response-projection structured_only \
  --report "$RUNNER_TEMP/blender-terminal-plan.json" || status=$?
"${runner[@]}" --entry task-jsonl --pointer-sequence --response-projection structured_only \
  --report "$RUNNER_TEMP/blender-terminal-pointer.json" || status=$?
"${runner[@]}" --entry task-jsonl --checkpoint-resume --response-projection structured_only \
  --report "$RUNNER_TEMP/blender-terminal-checkpoint.json" || status=$?
python -B scripts/test_blender_projection.py --terminal "$RUNNER_TEMP/blender-terminal-plan.json" --full "$RUNNER_TEMP/blender-projection-full.json" \
  --projected "$RUNNER_TEMP/blender-projection-structured.json" \
  --report "$RUNNER_TEMP/blender-projection-comparison.json" || status=$?
if [[ "$RUNNER_OS" == "Linux" ]]; then
  bash scripts/ci_blender_dual_display.sh "$blender" || status=$?
fi
exit "$status"
