# Run a private X11 window with StageCut

Use this workflow for a new, disposable Linux application that needs foreground
pointer input. It runs a private Xvfb server, a non-reparenting window manager,
one application, the local DCC-MCP CUA connection and StageCut on the same
display. No host display is supplied. Failure stops the run without switching
to a resident host, a monitor recording or the user's foreground desktop.

An existing Windows HWND stays in its original session. For that case, use a
fresh authorized semantic observation, the exact element token and
`delivery_mode=background` for a supported control. Verify the result from
the application. Stop if that route is unavailable and the user needs their
mouse. A virtual monitor alone gives no independent input guarantee.

## Prerequisites

Run inside a trusted Linux environment, preferably a dedicated unprivileged
container without networking, host display sockets, input devices or user home
mounts. Display isolation alone provides no filesystem or process sandbox.
Use only approved applications and non-secret actions. The runner closes the
processes it owns on exit. Save any desired work in an explicitly chosen
location before the application exits. Avoid single-instance launchers,
forking applications and unsaved user documents.

Install Python 3.11+, Pillow, psutil, Xvfb, xauth and dwm. Make `dccmcp`,
`dcc-cua` and `stagecut` available on PATH. The native counter example
also uses a C compiler, pkg-config and GTK 3 development files. A tested
combination uses Ubuntu 26.04, DCC-CUA 1.32.0, dccmcp 0.23.4 and StageCut
0.11.0. Run these commands from the repository root.

```sh
work=$(mktemp -d)
cc scripts/fixtures/private_display_counter.c -o "$work/counter" $(pkg-config --cflags --libs gtk+-3.0)
cat > "$work/plan.json" <<'EOF'
[
  {"action":"move","x":210,"y":265},
  {"action":"click","x":345,"y":285},
  {"action":"click","x":516,"y":300},
  {"action":"click","x":660,"y":345},
  {"action":"click","x":753,"y":375}
]
EOF
echo "$work/run"
python3 -B scripts/cua_private_display.py --plan "$work/plan.json" \
  --output "$work/run" -- "$work/counter" "$work/run/clicks.txt"
```

The output directory must be new. The process prints a binding and waits
up to five minutes. Report provider, runtime version, PID, native window ID
(XID) and display before the first observation or input. Follow the user's
authorization and confirmation requirements. In a second shell in the same
environment, set `run` to the printed output directory. After verifying the
binding, acknowledge that run using its printed challenge.

```sh
printf '%s\n' 'REPLACE_WITH_THIS_RUN_CHALLENGE' > "$run/ack.tmp"
mv "$run/ack.tmp" "$run/continue"
```

The acknowledgement synchronizes the operator and runner. DCC-CUA still
requires its own exact-window task grant. A new run has a fresh challenge
even when a container reuses the same numeric PID and XID.

## Actions and verification

Supply one JSON array of 1 to 64 steps. Use window-local image pixels. The
[Linux native route](linux-exact-pixels.md) applies its own limits to every
step. Supported actions are `move` and `click` with `x` and `y`, `drag` with
a `path` of points and optional `duration_ms`, and `key_sequence` with
a `keys` array and optional `delay_ms`. The runner binds only the requested
actions. Do not put credentials or sensitive content in plans, arguments or
recordings. Application state can appear in video and window metadata.

StageCut records only the selected XID. The runner waits for encoded bytes,
checks the recorder and foreground before dispatch, and requires a fresh
post-action observation. A refused step or lost session stops the plan.
Never replay a partially completed plan without independent state readback.

- Play `window.mp4` and inspect `window.json` for the source and capture timing.
  An intentional interrupt finalizes the continuous recording after the last
  step. Separate popup windows and the host pointer are outside the recording.
- Check `receipt.json` for delivery, frame changes and cleanup. A frame change
  alone cannot prove the intended application result.
- For this fixture, `clicks.txt` must contain four lines with 1, 2, 3 and 4.
  For other applications, substitute the absolute application path and use
  their own result checks. A failed run may retain partial video for diagnosis.
