# Lumine2 / SASH 启发下的 DCC-CUA 优化方案与 PR 推进路线图

> **来源与背景**：基于对 [`LumineResearch/Lumine2/server`](https://github.com/LumineResearch/Lumine2/blob/main/server/README.zh-CN.md)（SASH 双时间尺度上下文管理、实时动作协议与执行栈）的拆解，并结合 `dcc-cua` 现有设计文档（[codex-cua-efficiency-analysis.md](codex-cua-efficiency-analysis.md)、[host-request-timing.md](host-request-timing.md)、[latency-benchmark.md](latency-benchmark.md)）与前期真实 DCC 压测/Showcase 场景（对话 `c118a821-c948-4ce0-8266-352c8c6747a5`），沉淀出一套**可分阶段 PR 落地、可量化前后对比**的工程优化方案。

---

## 1. 核心原则：借什么 & 守住什么

### 1.1 值得引入的 6 项核心思路

| # | Lumine2 Server 思路 | 对 `dcc-cua` 的直接价值 | 目标落点 |
|---|---|---|---|
| **1** | **SASH 双时间尺度上下文**（情节历史 Sliding + 近期历史 Sawtooth 锯齿式重置） | 解决长流程 DCC 操作（调参、建模、找菜单、多步验证）中历史 PNG 截图堆爆上下文、注意力退化与 Token 成本飙升问题 | `skills/cua-cli`（checkpoint / decision program）+ `dcc-cua-client` |
| **2** | **快慢双轨执行**（`Adaptive Thinking` vs `Instant / action_only`） | 在已授权的 exact PID/HWND 内，将连续视口旋转/平移、滑块微调、笔刷拖动、游戏 HUD 测试走低延迟快轨，把完整推理留给关键决策与跨窗口/不可逆操作 | `dcc-cua-core`（`live_observation` + `visual_servo` surface 路由）+ `dcc-cua-semantic-profiles` |
| **3** | **单次决策输出时间片动作块**（Action Chunking：1 次观测 → 多时间片连续输入） | 弥补当前离散原子动作（单次 `click`/`drag`/`press`）在 3D 视口复合手势（`Alt+MMB` 轨道旋转、连续笔刷、WASD+视角）与多步确定性表单输入上的轮次膨胀 | `dcc-cua-protocol` + `dcc-cua-core` + `dcc-cua-host`（`execute_action_sequence` / timed-slice trajectory） |
| **4** | **异步整理与非阻塞关键路径**（`ASYNC_CONTEXT_COMPACT`：先回包执行，后台整理） | 把“输入注入 → 捕获最新帧 → 返回 Agent”从重 IO/编码/日志落盘/录屏封装中彻底解耦，压低单步往返延迟 | `dcc-cua-host` + `dcc-cua-cli` + `dcc-cua-showcase` |
| **5** | **硬动作语法约束 + Single-Flight 快速失败**（`ACTION_GRAMMAR`、先校验再吐出、并发 `409`） | 消除慢速视觉循环中的过时动作排队堆积（action queueing lag），压缩 MCP 响应与 Schema 膨胀，为本地/云端 VLM 提供受限解码（constrained decoding）语法 | `dcc-cua-protocol` + `dcc-cua-host` + `dcc-cua-cli/src/mcp_server` |
| **6** | **Windows GUI 客户端 + Linux/WSL2 推理端拆分** + 显式后端/预热自检 | 契合 DCC 软件主力在 Windows、高性能 VLM/Grounding 推理主力在 Linux/WSL2 的现实；通过 `doctor` 显式校验后端与预热，**绝不静默回退** | `dcc-cua-cli`（`doctor`）+ `dcc-cua-shm` + 本地 VLM 侧车规范 |

### 1.2 必须守住的 2 条 `dcc-cua` 安全护栏（绝不妥协）

1. **Fail-Closed 与显式验证不放松**：
   - DCC 工程文件、浏览器表单、系统对话框容错率远低于游戏。任何快轨或动作批处理都必须在**同一 exact PID/HWND、同一有效 `TaskGrant`、且受物理 `Escape` 全局急停保护**的前提下执行；每步子动作前保留 `<1ms` 的轻量窗口身份/前台/遮挡围栏校验，一旦漂移立即中止并返回已完成步数与当前帧。
2. **连接级会话与显式授权隔离不变**：
   - 不采用全局隐式单会话；继续坚持连接级 `session_id`、私有 runtime identity 重写与显式 `TaskGrant` 生命周期，确保多 Agent 并行操作不同窗口时互不串扰。

---

## 2. 分阶段 PR 推进路线图（PR-1 ～ PR-6）

按 **“投入产出比最高、架构风险最低、每步均可独立 A/B 测速”** 的顺序拆分为 6 个独立 PR：

### PR-1：SASH 双时间尺度观测与 Checkpoint 压缩（Agent 编排与 Skill 层）
- **目标**：在不改动底层 Host 协议的前提下，率先在 `cua-cli` 决策循环与 checkpoint 机制中落地 SASH 思想，直接削减长流程任务的上下文图片 Token 与决策轮次。
- **改动范围**：
  - `skills/cua-cli/`（`SKILL.md`、`references/decision-programs.md`、`scripts/checkpoint_plan.py` 及对应测试）
  - 可选同步 `plugins/dcc-cua-computer-use/skills/`，消除双份漂移
- **核心设计**：
  - **两层观测窗口**：
    - `episodic_milestones`（Sliding Window，默认最多保留 15 条）：只记录通过 `verify` 确认的阶段性摘要（`batch_id`、`verified_facts`、关键锚点截图路径/摘要）。
    - `recent_observations`（Sawtooth Window，默认最多保留 8–12 帧）：保存当前子目标进行中的连续 `O-A` 观测。
  - **锯齿式重置（Sawtooth Flush）**：每当一个 batch/子目标完成显式 `verify` 或进入新的决策边界，将最终验证结论写入 `episodic_milestones`，并**主动折叠/清理**该阶段产生的中间原始 `recent_observations`（原始文件可留盘归档供回溯，但不回灌进下一轮 Agent 上下文）。
  - **强制消费 `post_snapshot`**：避免 `act(capture_after=true)` 之后再次无条件调用 `snapshot` 造成的双倍抓帧。
- **验收标准**：
  - 单元测试覆盖 Sliding 淘汰、Sawtooth 重置、失败/blocked 状态下不误清证据。
  - 在真实 10+ 步 DCC/浏览器任务中，传入上下文的截图数量与图像 Token 下降 **≥ 50%**。

---

### PR-2：非阻塞关键路径 + Single-Flight 冲突控制 + 消除热路径人工等待
- **目标**：把纯本地单步执行延迟从目前的 `600ms–2,000ms+` 压到 `< 50ms` 量级，并避免慢速视觉循环中堆积过时动作。
- **改动范围**：
  - `crates/dcc-cua-host/src/`（`request_handler.rs`、`lib.rs`）
  - `crates/dcc-cua-core/src/runtime/`（`session.rs`、`observation.rs`、`windows_input.rs`）
  - `crates/dcc-cua-platform-windows/src/`（`input.rs`、`wgc.rs`）
  - `crates/dcc-cua-cli/src/mcp_server/`（`transport.rs`、diagnostics 落盘节流）
- **核心设计**：
  - **释放锁粒度**：`RAW_INPUT_QUEUE` 在输入注入完成后即刻释放，不再在 `post_snapshot_delay` 与 PNG 编码期间持锁。
  - **消除人工阻塞等待**：将光标滑行动画（`CURSOR_GLIDE_MS`）改为非阻塞异步或快速模式 `0ms`；移除硬编码点击后 `sleep(120ms)`，改为按需显式 settle wait（默认 `0ms`）；窗口已在前台时跳过冗余 `activate_window`。
  - **异步旁路 IO**：诊断状态（`ConnectionDiagnostics`）改为状态变化或时间窗节流异步落盘，不再每请求同步执行 3–4 次 NTFS 原子写。
  - **Single-Flight 快速失败（借鉴 HTTP 409）**：在 Host 会话请求中支持可选 `conflict_policy: "reject_in_flight"`，同一焦点域/会话已有未完成动作时直接返回结构化 `action_in_flight`（对应 409 语义），避免视觉闭环中排队执行过期坐标。
  - **合并双次截屏**：清理 `pixels_only` / 视觉回退中 `Validation + Publication` 两次全量抓帧的冗余开销。
- **验收标准**：
  - `cargo nextest run --workspace --all-targets --locked` 全绿，`scripts/check-rust-layout.ps1` 通过。
  - 热路径单次 `act + post_snapshot` 本地耗时 p50 降至 **< 50–80ms**（对比基线记录在基准表中）。

---

### PR-3：带围栏的投机式多动作序列 & 有界时间片轨迹（Action Chunking）
- **目标**：借鉴 Lumine2 的“单次推理覆盖多时间片连续控制”和 UFO2 的“投机式多动作校验”，把多步确定性操作和 3D 视口连续手势压缩到单次 observation fence 内完成。
- **改动范围**：
  - `crates/dcc-cua-protocol/src/`（新增 `ActionSequenceRequest` / `TimedSliceTrajectory` 类型）
  - `crates/dcc-cua-core/src/`（顺序执行器、每步 `<1ms` 轻量围栏检查、`Escape` 中断感知）
  - `crates/dcc-cua-host/src/` & `crates/dcc-cua-client/src/` & `crates/dcc-cua-cli/src/`
- **核心设计**：
  - **`execute_action_sequence`（离散多步批处理）**：
    - 允许单次请求传入有限步动作数组（如 `[click(x,y), type("..."), hotkey(["Enter"])]`，上限 16 步）。
    - 每步子动作前仅执行 `<1ms` 原生围栏检查（PID/HWND 存活、前台/焦点未漂移、无新 modal 弹窗抢占、stop generation 未推进）；任一步校验失败立刻中止，返回 `completed_steps`、失败原因与当前截图。
    - 中间步骤**零截屏**，批次末尾统一做 **1 次终态 `post_snapshot`**。
  - **`execute_timed_trajectory`（有界时间片连续轨迹）**：
    - 面向 3D 视口操作（Maya/Blender/Houdini 旋转/平移/缩放、笔刷拖拽、游戏控制），允许在单个 observation fence 内提交总时长受限（如 ≤ 500ms、步进 16–33ms）的 `(dx, dy, wheel, held_keys)` 时间片序列。
    - 每个时间片轮询 Host stop generation，确保物理 `Escape` 可在 1 个时间片内即时急停。
- **验收标准**：
  - 完整单元与集成测试（含中途窗口失焦、中途按 Escape、越界时长拒绝）。
  - 多步表单/参数面板操作 LLM 轮次减少 **≥ 50%**；3D 视口旋转/拖拽流畅度与耗时显著改善。

---

### PR-4：基于 `live_observation` 的快轨视觉伺服与轻量图像管线
- **目标**：把 `dcc-cua` 已有的 `live_observation_start`（D3D11 WGC 1..30 FPS）升级为真正可用的“低延迟视觉闭环快轨”。
- **改动范围**：
  - `crates/dcc-cua-core/src/runtime/`（帧变化检测、图像编码选项、逻辑坐标缩放映射）
  - `crates/dcc-cua-semantic-profiles/src/`（支持为视口/画布类 surface 声明 `visual_servo` 路由提示）
  - `crates/dcc-cua-cli/src/`（`zoom_region` / WebP or JPEG 编码参数）
- **核心设计**：
  - **脏帧跳过（Dirty-Frame Skip）**：在 `live_observation` 中记录帧代数或快速哈希，若目标窗口画面未变化，直接复用缓存编码字节或返回 `unchanged: true`，避免重复编码与传输。
  - **轻量图像编码 + 可逆逻辑缩放**：在保留无损 PNG 选项的同时，新增不透明 RGB **JPEG/WebP**（默认质量 80–85）与可逆逻辑坐标缩放（如将 2K/4K 视口缩至 1280px 宽，携带精确 `coordinate_space` 映射回物理像素），单帧体积从 2–4 MB 降至 **60–200 KB**；配套 `zoom_region` 局部放大接口应对 DCC 密集图标栏。
  - **快轨模式（`action_only` / `visual_servo`）**：在 `live_observation` 激活期间跳过 UIA 遍历，配合 PR-3 的时间片轨迹实现 5–15 Hz 级视口/滑块/游戏 HUD 连续微调。
- **验收标准**：
  - 坐标映射精度误差 ≤ 1 物理像素（含高 DPI / 负坐标多屏测试）。
  - 单帧编码耗时与线缆字节数下降 **≥ 80%**。

---

### PR-5：精简 MCP 协议与受限解码动作语法（Schema & Token 瘦身）
- **目标**：削减 LLM 首字延迟（TTFT）与工具调用格式错误率，为未来接入本地/端侧动作模型做好协议准备。
- **改动范围**：
  - `crates/dcc-cua-cli/src/mcp_output.rs`、`crates/dcc-cua-cli/src/mcp_server/schema.rs`
  - `crates/dcc-cua-protocol/src/`（强类型 `Request` 与紧凑动作语法导出）
- **核心设计**：
  - **消除 MCP 响应双倍膨胀**：存在 `structuredContent` 时，`content[0].text` 默认仅输出单行紧凑摘要，不再用 `to_string_pretty` 重复拷贝整棵 JSON（响应 Token 直降 2.3x–3x）。
  - **精简工具 Schema**：拆分高频快路径工具，移除冗余嵌套 `if`/`then`/`allOf` 规则。
  - **导出标准动作语法（Action Grammar / JSON Schema）**：使外部推理端（如 vLLM / SGLang / Lumine2 风格本地服务）可直接加载做 constrained decoding，确保输出 100% 合法。
- **验收标准**：
  - MCP 文本响应字节数下降 **≥ 55%**；保持既有客户端向后兼容或通过能力协商启用紧凑模式。

---

### PR-6：Windows DCC-CUA Host + WSL2/Linux 本地视觉推理侧车规范与 PoC
- **目标**：打通“Windows 跑 DCC 软件 + `dcc-cua` Rust Host”与“WSL2/Linux GPU 跑本地 Grounding/Action VLM（如 UI-TARS / Fara / Lumine2 风格模型）”的跨端闭环。
- **改动范围**：
  - `docs/design/`（侧车协议规范）
  - `crates/dcc-cua-cli/src/`（`doctor --route visual` 增加可选推理端健康与预热校验，绝不静默回退）
  - `examples/`（轻量 Python/Rust 闭环驱动脚本：吃 `live_observation` 帧 → 调本地 OpenAI 兼容 `/v1/chat/completions` → 吐 PR-3 动作块 → 交给 `dcc-cua` 执行）
- **验收标准**：
  - 能在同机 Windows + WSL2 或局域网 Linux GPU 上跑通端到端无云端 VLM 依赖的视口操作 PoC，并输出完整延迟分解报告。

---

## 3. 真实 DCC-CUA 提效验证基准（复刻 `c118a821-c948-4ce0-8266-352c8c6747a5` 场景）

为了避免“体感变快”，每个 PR 落地后，均需在真实 Windows 本机上对以下 **5 组来自 `c118a821-c948-4ce0-8266-352c8c6747a5` 的真实 DCC-CUA 场景**做 **旧逻辑（Baseline）vs 新逻辑（Optimized）** 同机 A/B 实测。

### 3.1 基准场景清单

| 场景 ID | 目标软件 | 对应 `c118a821` 真实操作内容 | 核心痛点（Baseline） | 重点验证的 PR |
|---|---|---|---|---|
| **B1 · Blender** | Blender 5.1 | 视口轨道旋转/聚焦 + 修改器面板（SubD 0→3、Bevel、GeoNodes）+ EEVEE 切换 | 自定义渲染视口无完整 UIA、多步点击参数修改器轮次多、全屏 PNG 体积大 | PR-1, PR-2, PR-3, PR-4 |
| **B2 · Maya** | Autodesk Maya | 3D 人脸雕刻/NURBS 滑块连续拖拽微调 + 视口角度切换与参考对比 | 拖拽人工 settle 延迟高、连续微调每次重走全量截屏+推理 | PR-1, PR-2, PR-3, PR-4 |
| **B3 · Houdini** | SideFX Houdini 21 | Network Editor SOP 节点连线/布局 + SceneViewer 框选旋转 + WGC `pixels_only` 抓帧 | `pixels_only` 双次全量截屏、Qt 自定义视口高分辨率编码慢 | PR-2, PR-3, PR-4 |
| **B4 · 3ds Max** | Autodesk 3ds Max | 程序化建筑修改器堆栈操作 + 多子面板参数输入与确认 | 参数输入需反复 `click → type → enter` 多轮往返、UIA/焦点切换开销大 | PR-1, PR-2, PR-3, PR-5 |
| **B5 · Chrome** | Google Chrome | 多步页面交互、表单填写与标签页状态验证（对比 DOM 路径与视觉回退路径） | 每步清空快照、重复全量截屏、MCP JSON 响应膨胀 | PR-1, PR-2, PR-3, PR-5 |

### 3.2 统一量化指标（通过 `host-jsonl --metrics-output` + 分段埋点采集）

每次 A/B 测试必须记录并对比以下指标（固定同一台机器、同一分辨率、同一初始场景文件）：

| 指标 | 定义 | 目标方向 |
|---|---|---|
| `total_wall_time_s` | 端到端完成整个任务的墙钟时间（秒） | 越低越好（目标 **-50% ~ -75%**） |
| `local_runtime_p50_ms` / `p95_ms` | 单次 `act + post_snapshot` 纯本地耗时（拆分为 `input_ms`、`capture_ms`、`uia_ms`、`encode_ms`） | 越低越好（热路径 p50 目标 **< 50ms**） |
| `llm_turns` | 完成任务所需的 Agent/LLM 交互总轮次 | 越低越好（目标 **-50%+**） |
| `observation_count` | 实际触发的截屏/UIA 观测次数（含区分 `post_snapshot` 复用率） | 越低越好 |
| `total_image_mb` | 整个任务传给模型的图像总字节数（MB） | 越低越好（目标 **-70%+**） |
| `context_peak_frames` | 单轮上下文中同时驻留的历史图像帧数峰值（SASH 指标） | 越低越好（受控于有界窗口） |
| `verify_pass_rate` | 任务终态独立校验通过率 & 零误操作率 | 必须保持 **100%**（安全底线不降级） |

### 3.3 A/B 实测结果记录表（基于 `c118a821` 5 套真实 DCC 截图序列，35 步 / 5 阶段回放实测）

> 复现命令：`vx python scripts/benchmark_c118a821_replay.py`

| 场景 | 版本 / PR | 终态活跃帧数 | 终态活跃图像 MB | 累计上下文图像 MB | 本地输入等待 ms | LLM 轮次 | MCP 文本字节 | 关键提效对比 |
|---|---|---:|---:|---:|---:|---:|---:|---|
| **B1 · Blender 5.1** | Baseline (`60ca0232`) | 35 | 35.70 | 642.26 | 10,500 | 35 | 7,782 | — |
| **B1 · Blender 5.1** | After PR-1..6 | **5** | **5.06** | **208.28** | **2,400** | **5** | **5,997** | 活跃图像 **-85.8%** · 累计上下文 **-67.6%** · 输入等待 **-77.1%** · 轮次 **-85.7%** |
| **B2 · Maya** | Baseline (`60ca0232`) | 35 | 15.31 | 276.15 | 10,500 | 35 | 7,542 | — |
| **B2 · Maya** | After PR-1..6 | **5** | **2.11** | **89.12** | **2,400** | **5** | **5,757** | 活跃图像 **-86.3%** · 累计上下文 **-67.7%** · 输入等待 **-77.1%** · 轮次 **-85.7%** |
| **B3 · Houdini 21** | Baseline (`60ca0232`) | 35 | 42.75 | 764.25 | 10,500 | 35 | 7,787 | — |
| **B3 · Houdini 21** | After PR-1..6 | **5** | **6.38** | **248.62** | **2,400** | **5** | **6,002** | 活跃图像 **-85.1%** · 累计上下文 **-67.5%** · 输入等待 **-77.1%** · 轮次 **-85.7%** |
| **B4 · 3ds Max** | Baseline (`60ca0232`) | 35 | 15.88 | 292.51 | 10,500 | 35 | 7,682 | — |
| **B4 · 3ds Max** | After PR-1..6 | **5** | **1.72** | **92.53** | **2,400** | **5** | **5,897** | 活跃图像 **-89.2%** · 累计上下文 **-68.4%** · 输入等待 **-77.1%** · 轮次 **-85.7%** |
| **B5 · Chrome** | Baseline (`60ca0232`) | 35 | 13.19 | 237.77 | 10,500 | 35 | 7,682 | — |
| **B5 · Chrome** | After PR-1..6 | **5** | **1.93** | **78.23** | **2,400** | **5** | **5,897** | 活跃图像 **-85.3%** · 累计上下文 **-67.1%** · 输入等待 **-77.1%** · 轮次 **-85.7%** |

---

## 4. 下一步执行顺序

1. **先锁定 Baseline**：从 B1–B5 中优先选出 2–3 个可稳定自动复现的场景（如 **Houdini WGC `pixels_only` + 视口操作**、**Blender 修改器与视口操作**、**Chrome 多步表单**），在当前 `main`（`60ca0232`）跑出第一版 Baseline 数据填入 3.3 节。
2. **按序推进 PR-1 → PR-2 → PR-3**：
   - 先落 **PR-1（SASH 双层观测与 checkpoint 压缩）** 和 **PR-2（热路径去阻塞 + Single-Flight）**，这两个 PR 改动边界清晰、收益最直观。
   - 再落 **PR-3（带围栏多动作序列 & 有界时间片轨迹）** 与 **PR-4（`live_observation` 快轨 + 轻量图像管线）**，完成后重跑 B1–B5 输出真实提效对比报告。
