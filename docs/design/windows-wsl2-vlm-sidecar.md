# Windows DCC-CUA Host + WSL2/Linux 本地 VLM 推理侧车规范

> 对应路线图 [lumine2-sash-cua-optimization-plan.md](lumine2-sash-cua-optimization-plan.md) 中的 **PR-6**。

## 1. 架构分工

借鉴 Lumine2 Server 的“Windows 跑软件与轻量客户端 + WSL2/Linux GPU 跑优化内核推理服务端”拆分模式：

```text
+------------------------------------------+        HTTP (localhost:8000 / LAN)        +-----------------------------------------+
| Windows Interactive Desktop              |  <=====================================>  | WSL2 / Linux GPU Inference Server       |
|                                          |                                           | (Lumine2 Server / vLLM / SGLang)        |
|  - Live DCC (Blender/Maya/Houdini/Max)   |  1. Send current frame + system prompt    |  - Stateful SASH / KV-cache or          |
|  - dcc-cua Resident Host (Rust)          |     (scaled RGB PNG / JPEG, single frame) |    stateless Grounding VLM              |
|    * Exact PID/HWND binding & fence      |  2. Receive compact action chunk JSON     |  - Constrained decoding via             |
|    * D3D11 WGC live_observation (1-30Hz) |     (sequence or 6x33ms trajectory)       |    compact_action_grammar_schema()      |
|    * Physical Escape global stop         |  3. Validate locally -> dispatch ->       |  - /health explicit backend & warmup    |
|    * SASH context + fail-closed verify   |     dirty-frame skip / sawtooth compact   |    status (no silent fallback)          |
+------------------------------------------+                                           +-----------------------------------------+
```

## 2. 协议与安全边界

1. **客户端只发当前帧（Delta Frame Submission）**：
   - 上层编排器使用 `SashObservationContext`（[sash_context.py](../../skills/cua-cli/scripts/sash_context.py)）管理两层观测历史；当后端是有状态服务（如 Lumine2 Server）时，每次只发 `system` + 当前最新帧；当后端是无状态 OpenAI 兼容服务时，仅发送 `render_context()` 裁剪后的活跃帧。
2. **受限解码 + 本地二次校验**：
   - 推理侧优先加载 `dcc_cua_protocol::action_chunk::compact_action_grammar_schema()` 做受限解码；
   - Windows 侧在执行前**始终**进行本地严格校验（`ActionSequenceRequest::validate` / `TimedTrajectoryRequest::validate`），任何越界坐标、超长轨迹（> 500ms）或非法按钮一律 fail-closed 拒绝。
3. **显式预热与健康检查（绝不静默回退）**：
   - 启动视觉伺服循环前，必须先检查：
     1. Windows 侧：`dcc-cua doctor --route visual` 确认 `visual.ready == true`；
     2. 推理侧：`GET /health` 返回 `status == "ok"` 且报告实际 `engine` / `mode` / `warmup_verified`。
   - 任一侧未就绪立即返回明确错误，不静默回退到无保护桌面点击。
4. **单飞行防队列滞后（Single-Flight）**：
   - 实时视觉伺服请求携带 `conflict_policy: "reject_in_flight"`，若上一帧动作尚未执行完，Host 立即返回 `request_in_progress`（409 语义），避免排队执行过期坐标。

## 3. 参考实现

参见 [examples/lumine_vlm_sidecar_loop.py](../../examples/lumine_vlm_sidecar_loop.py) 与对应单测 [scripts/test_lumine_sidecar_loop.py](../../scripts/test_lumine_sidecar_loop.py)。
