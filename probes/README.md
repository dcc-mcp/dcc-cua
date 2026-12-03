# In-Process Semantic Probes for `dcc-cua`

Lightweight, zero-dependency in-process semantic probes that bypass slow OS
accessibility trees (`QAccessible::setActive(true)` stalls on Qt, missing UIA
providers on UE 4.18 Slate) and non-interactive desktop isolation, delivering
**1–4 ms** semantic snapshots and focus-free constrained actions.

## Included Probes

| Probe | Target Hosts | Transport & Schema | Dependencies |
| :--- | :--- | :--- | :--- |
| [qt/dcc_cua_qt_probe.py](qt/dcc_cua_qt_probe.py) | Maya (2020–2026), Houdini, Nuke, 3ds Max, Substance, SpeedTree | `QtNetwork.QLocalServer` (`\\.\pipe\dcc-cua-qt-<pid>` / Unix socket), `dcc-cua.qt-probe.v1` | Zero (stdlib + host's active `PySide`/`PySide2`/`PySide6`/`PyQt4–6`, Py 2.7 & 3.7+) |
| [ue/dcc_cua_ue_probe.py](ue/dcc_cua_ue_probe.py) | Unreal Engine 5.x (verified on UE 5.5.4 & 5.7.4) | In-process `unreal` Python API + bilingual (`en` / `zh-Hans`) intent/axis resolver, `dcc-cua.ue-probe.v1` | Zero (built-in `PythonScriptPlugin` + `SequencerScripting`) |
| `DccMcpUnreal` C++ (`FDccMcpCuaPipeServer`) | Unreal Engine 4.18 – 5.x (verified on UE 4.18.3 & 5.7.4) | Native Windows Named Pipe `\\.\pipe\dcc-cua-ue-<pid>`, `dcc-cua.ue-probe.v1` | Built into `dcc-mcp-unreal` plugin (no Python required on UE 4.18) |

## Rust Client

The unified Windows Named Pipe client lives in
`crates/dcc-cua-platform-windows/src/probe_client.rs` (`InProcessProbeClient`),
supporting automatic receipt discovery under
`%LOCALAPPDATA%\dcc-cua\ue-probes\ue-<pid>.json`.

## Security Contract

All probes enforce parity with `dcc-cua`'s browser extension security boundary:
- Local-only transport (`\\.\pipe\...` with `PIPE_REJECT_REMOTE_CLIENTS` / loopback).
- Per-session random token authentication.
- Bounded node counts (`max_nodes`) and one-shot `snapshot_id` + `ref` consumption.
- Password / sensitive controls are marked `sensitive: true`, never have their
  values read in snapshots, and reject automated typing with `trusted_human_required`.
