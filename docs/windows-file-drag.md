# Verify a Windows file drag in one window

The [fixture](../scripts/fixtures/windows_file_drag.cs) owns both regions of
one HWND. It creates a fresh, disposable text file next to the executable.
Only the source starts an OLE copy with a `FileDrop` data object. The receiver
checks the exact single path and compares every byte with the generated sample.
It never opens a caller-selected file. Closing the fixture releases the sample.

## Build and check without a desktop

From the repository root in PowerShell, use a local writable checkout.

```powershell
$dir = New-Item -ItemType Directory -Force -Path .\target\file-drag-fixture
$exe = Join-Path $dir.FullName 'FileDragFixture.exe'
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /warnaserror /target:exe /r:System.Drawing.dll /r:System.Windows.Forms.dll "/out:$exe" scripts\fixtures\windows_file_drag.cs
if ($LASTEXITCODE -ne 0) { throw 'Fixture compilation failed' }
& $exe --self-test
if ($LASTEXITCODE -ne 0) { throw 'Payload checks failed' }
```

This checks the file verifier only. It creates no window and sends no input.

## Opt-in desktop run

1. On an authorized interactive test desktop, the operator starts `& $exe --show`.
   Keep its console available for the run ID, PID, HWND and final receipt.
   Use only the fixture HWND. Leave Explorer, the clipboard and other apps alone.
2. On one persistent DCC-CUA connection, start an exact `window` task with
   `observation_mode: "pixels_only"`. Grant only `snapshot`, `execute_action`,
   `get_input_state` and `poll_session_events` with this single action scope.

   ```json
   {"action":"drag","input_kind":"raw_input","secret_input":false,"authorization_category":"raw_input"}
   ```

3. Check the returned PID/HWND against the fixture. Report
   `provider=dcc-cua runtime=<version> pid=<pid> hwnd=<hwnd>` with the actual
   binding before any observation or input. Start a continuous StageCut recording
   of that window only. Keep the normal overlay yield and restore enabled.
4. Require ready input and a visible, unminimized foreground fixture. If the
   user owns the foreground, use `get_input_state.latest_sequence` as
   `poll_session_events.after_sequence` with a bounded `timeout_ms` of up to
   30000. A return event never authorizes a retry. Recheck the live task and
   binding, then take a fresh passive snapshot. Stop on interruption or drift.
5. From that snapshot, choose the centers of **Drag sample** and **Drop here**.
   Send one `execute_action` with the latest `observation_id`, `capture_after: true`
   and a foreground `raw_input` `drag` with `intent: "ordinary_edit"`, `button: "left"`,
   two screenshot-local `path` points, `duration_ms: 800` and `steps: 32`.
   Keep the full path inside the client area. Never add `files` or `payload`
   to `drag`. Unknown fields may be ignored. There is no native `file_drop` scope.
6. Require all of the following for this run ID. The action succeeded, the
   receiver reported `enter=True over=True received=True effect=Copy verified=True`,
   and a fresh observation shows **Verified one file**. Check that StageCut
   captured the trigger, movement and result. Report missing layers or recording
   failures separately. Stop recording and call `stop_task` even on failure.
   Never replay uncertain input.

This run demonstrates a single-window application drag. It cannot establish
cross-window delivery, arbitrary payload injection or another app's import behavior.
