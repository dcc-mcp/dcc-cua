# Human Pointer Takeover

DCC-CUA treats the physical human pointer as a process-wide priority signal for
foreground input. This protects a shared desktop when several agent sessions
are waiting on the same native input queue.

> **Platform scope:** Automatic low-level pointer monitoring
> (`human_pointer_takeover_v1`) is currently implemented on Windows only. On
> other platforms `wait_for_human_quiet` is a no-op and the capability is not
> advertised.

## Contract

1. The first meaningful physical pointer gesture after monitoring starts closes
   agent input admission for the whole Host process. Monitoring starts lazily on
   the first input-turn request rather than at Host startup, so gestures before
   that request are not tracked and cannot be relied on to pause agent input.
2. Controller-injected pointer events are ignored. They cannot trigger a human
   takeover.
3. Short accidental movement is ignored. A meaningful path currently requires
   at least 80 pixels of path length, 32 pixels of net movement, and either 25
   degrees of direction change or 64 pixels of net movement.
4. A yielded session stays in standby while meaningful human activity continues.
   Wheel events alone do not extend the quiet deadline when scrolling starts
   more than 750 ms after the last meaningful gesture.
5. After 5 seconds without another meaningful human gesture, the lease becomes
   idle-eligible. Quiet time alone never clears the pause. The operator must
   first approve a completed fresh observation for the same PID/HWND and then
   call `resume_session`. If no such observation exists, the pending action
   returns a user-interrupted result so the agent can refresh instead of
   retrying blindly.
6. A pressed human button prevents resumption until release.
7. The guard stores only sanitized activity kind, provenance, held-button bits
   and the meaningful-motion decision. It does not retain pointer coordinates
   or key contents.

## Failure behavior

If the Windows low-level pointer observer cannot start, the Host reports the
monitoring failure and keeps input admission closed. A controller must not
silently continue without the human boundary.

The guard is separate from the cross-agent FIFO. The FIFO prevents agents from
overlapping each other. Human takeover pauses that FIFO for every agent until
the quiet period and the normal observation gates have completed.
