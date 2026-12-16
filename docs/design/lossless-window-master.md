# Lossless sources for camera moves

## Select the recording mode

The default Windows recording still produces a silent, lightweight H.264 MP4 capped
at 1600 × 900 and its existing capture proof. Choose `--quality master` when the
edit will zoom, pan across text or compare small details. It retains the same
proxy and an additional losslessly compressed BGRA window stream. Only use a
previously inspected authorized window. Announce the provider, runtime version,
process ID and HWND before the first observation. The recorder is passive and
does not change focus. An inactive editor can redraw slowly.

In a Python 3.11+ environment with an installed DCC-MCP CLI, install the
dependencies from `requirements-master.txt`. The tested export stack used Python
3.13, PyAV 19.1.0 with libx264rgb, NumPy 2.5.5 and zstandard 0.26.0. Use the
StageCut version with `import-cua` when requesting an editable project.

Set `$runtimeVersion` to the verified version of the selected executable.

```powershell
python scripts/cua_record_window.py --runtime $cua --version $runtimeVersion --pid $appPid --hwnd $window --label "Tree preview" --seconds 8 --out $take --quality master --project --stagecut $stagecut --sha256 $trustedStageCutDigest
python scripts/cua_zoom_check.py "$take/stagecut-project.json" --strict
```

Use a different empty output path for each take. Without StageCut, omit
`--project`, `--stagecut` and `--sha256`. To record now and encode later, add
`--archive-only` to `--quality master` and omit the StageCut options. For the
offline step, use the folder containing the original showcase manifest and the
binding of the recorded take.

```powershell
python scripts/cua_master.py $nativeFolder --pid $appPid --hwnd $window --output $newMasterMp4 --project $newProjectJson --stagecut $stagecut --sha256 $trustedStageCutDigest
```

The launch-only option `DCC_CUA_RECORDING_MASTER=lossless` is set on the
recorder process by the helper. The normal recording grant, exact target and
method allowlist remain in force. No new method receives untrusted pixel, path
or screen selectors. The recorder rejects missing authorization, audio, an
unverified capture backend and changing target identity or dimensions. WGC
master surfaces are bounded to 64 MiB each. For macOS, use the separate snapshot workflow. This profile supports native recording on Windows.

## Use the right file

- `showcase.mp4` is the original proxy. Keep the MP4, capture JSONL, manifest
  and master archive together.
- `showcase.master.bgra.zst` contains one Zstandard frame for every admitted
  MP4 sample in media sample order, with the original alpha bytes. The
  `capture_provenance.master` receipt identifies the format, dimensions, count,
  byte length and SHA-256. The timeline remains the existing capture JSONL.
- `master.mp4` is the editable, full-resolution, lossless H.264 RGB file.
  It preserves RGB and variable timestamps. Archive alpha is omitted. Every
  decoded frame is checked against the corresponding original RGB bytes and PTS.
  RGB H.264 requires a compatible software decoder. Many hardware-only players
  only accept the smaller distribution video.
- The optional project references the verified master after checking the
  original mapping in StageCut. Do the relink before adding camera moves.
  Coordinates authored against the proxy need conversion in both axes.
  StageCut's ordinary `import-cua` imports the proxy. Use this helper when
  targeting the additional master.
- The offline importer currently supports one finalized, continuous silent
  WGC segment. It refuses partial, paused or mixed sources. Watch free space.
  The UHD wind examples wrote roughly 45–62 MB/s of archive data, plus proxy,
  editable video and temporary exports. More complex footage can cost more.

## Plan the zoom

For a cover shot, the zoom ceiling is the smaller of crop width / target width
and crop height / target height. For a contain shot, use the displayed content
size after fitting. Side-by-side scenes use each pane's dimensions. Multiply
camera and local magnifier zooms if they overlap. A value over the ceiling
requires upsampling. A chosen crop smaller than the target needs a wider
source crop or a higher-resolution capture. Changing the delivery resolution
alone cannot restore discarded pixels.

`cua_zoom_check.py` checks local flat-camera clips and compare panes. It reports
the peak ratio per view. It also provides a conservative bound when a magnifier
overlaps only part of the camera animation. Strict mode exits with code 2 when
a view exceeds its budget. Perspective shots, custom insets, backdrops and
speed ramps need their own review. The tool evaluates geometry only. It does
not infer focus, texture resolution or the accuracy of a video codec.

Use the master for every reframe, retain the source crop and camera keyframes,
and make a single delivery encode from the edit. A conventional 1080p H.264
distribution render is intentionally lossy.
