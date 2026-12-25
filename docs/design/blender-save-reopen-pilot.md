# Blender save/reopen evidence pilot

A successful native input receipt describes delivery, not persistence. This
opt-in fixture checks the saved scene in a fresh Blender process without
reusing the live window, task, or in-memory state.

1. Open a disposable copy of the startup scene. Use DCC-CUA on that exact
   window to choose **Add > Text** and observe the new object.
2. Before saving, run the command below against the copy. Expect
   `missing_object` and a nonzero exit even though the UI edit succeeded.
3. Use DCC-CUA **File > Save** on the copy, then run the same command again.
   Expect `matched` and a zero exit.

From the repository root, substitute the path to the disposable copy:

    blender --background --factory-startup --disable-autoexec --python-exit-code 1 --python scripts/blender_save_reopen_proof.py -- ./fixture.blend --object Text --type FONT

Treat a nonzero exit or missing receipt as not verified. Report UI delivery
and file evidence separately. This checks object presence and type, not full
geometry quality. A local/remote comparison should use equivalent fresh
fixtures and report UI latency, reopen latency, and routing failures separately.
