<p align="center">
  <img src="assets/brand/dcc-cua-logo.png" alt="DCC-CUA Voxy Logo" width="880">
</p>

<p align="center">
  <a href="README.md">English</a> | 简体中文
</p>

# dcc-cua
[![Indexed on TensorBlock MCP Index](https://mcp-index.tensorblock.co/v1/servers/github-dcc-mcp-dcc-cua-8bb2b9b1/badge.svg)](https://www.tensorblock.co/mcp/servers/github-dcc-mcp-dcc-cua-8bb2b9b1)


`dcc-cua` 是基于开源 [CUA SDK](https://github.com/trycua/cua) 的跨平台
Computer Use Automation 运行时和命令行工具，支持 Windows、Linux 和 macOS。

[跨会话排队与决策历史](docs/design/cross-session-history.md) · [模型选择与受检脚本](docs/design/agent-planned-steps.md) · [脚本批处理](docs/design/agent-batch-handoff.md) · [全局版本检查与更新策略](docs/design/global-runtime-updates.md)

## 安装并启用官方 CLI

DCC-MCP 工具链的标准入口是 `dccmcp` CLI（`dcc-mcp-cli` 作为兼容别名保留）。
Agent 应安装官方构建，而不是从源码构建。如果系统中没有 `dccmcp`，请先征得
用户同意，再执行官方安装命令：

```bash
# Linux/macOS
curl -fsSL https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-core/main/scripts/install-cli.sh | sh

# Windows PowerShell
powershell -ExecutionPolicy Bypass -c "irm https://raw.githubusercontent.com/dcc-mcp/dcc-mcp-core/main/scripts/install-cli.ps1 | iex"
```

Windows 安装器会把 `%LOCALAPPDATA%\dcc-mcp\bin` 加入用户 `PATH`，并提示打开
新终端。**请先打开新终端再运行 `dccmcp`**，使新的 `PATH` 生效。Linux/macOS
下，如果当前 shell 未包含 `~/.local/bin`，请自行将其加入 `PATH`。

`dccmcp` 安装器只提供 CLI 及其兼容别名。下面的 `.mcp.json` MCP 服务启动的是
**独立的 `dcc-cua` 运行时可执行文件**。得到用户授权后，使用同一组件管理器安装并
校验官方运行时：

```powershell
dccmcp components ensure dcc-cua --yes
```

这里必须显式提供 `--yes`，因为该命令会修改共享安装目录。省略它会在写入前失败。
组件管理器会验证官方发布并协调默认用户目录中的运行时。开发构建请放在发布目录之外。
如果使用自定义布局，可从[正式发布资产](https://github.com/dcc-mcp/dcc-cua/releases/latest)
获取与 Rust target 匹配的归档，验证 SHA-256 后将 `dcc-cua` 放入自定义目录，并设置
`DCC_MCP_CUA_BINARY` 为绝对路径。还要把该自定义目录加入启动 Agent 客户端继承的
`PATH`，这样 `dcc-cua --version` 和 `.mcp.json` 中的 `command: dcc-cua`
才会解析到同一运行时。自更新要求文件名仍为 `dcc-cua`，请勿重命名。

官方 DCC-MCP Skill 与插件集成按照
[Agent 插件安装指南](https://github.com/dcc-mcp/dcc-mcp-agent-plugins#install)启用；
本运行时需启用随仓库提供的 [`dccCuaTaskAuthorization` MCP 服务](.mcp.json)。
随后验证 CLI、运行时可执行文件是否可解析，并在 Agent 客户端中确认 MCP 服务注册成功：

```bash
dccmcp --version
dcc-cua --version
```

请在包含 `.mcp.json` 的目录下运行此检查，即仓库检出的根目录或发行包解压后的
根目录；在其他目录运行会提示文件不存在：

```powershell
# Windows PowerShell：查看已配置的 MCP 服务命令
(Get-Content .mcp.json -Raw | ConvertFrom-Json).mcpServers.dccCuaTaskAuthorization.command
```

`dcc-cua manifest` 只描述运行时能力，**不能**证明 Agent 客户端已注册该 MCP 服务；
请到 Agent 的 MCP 服务列表中确认注册状态。

用 `dccmcp update check` 与 `dccmcp update` 保持官方 CLI 为最新版本。
运行时的自我更新流程为 `dcc-cua update --check` 与 `dcc-cua update --apply`；
无需单独安装驱动可执行文件。`dcc-cua` 是 Rust 运行时，不绑定 DCC 宿主的 Python
版本；作为使用方，它保留对 Python 3.7 嵌入式 DCC 宿主的兼容支持（组织红线维持至
2026-12-31）。

## 低延迟操作

[本地判断与画面变化等待](docs/design/low-latency-decisions.md)说明如何在同一条授权连接上一次核对多个控件，按完整网址查找分组里的标签，并在画面变化后再请求新图像。

## 真实建模演示

三段背包建模流程均录自绑定的应用窗口。GIF 循环播放，MP4 可在本地检出后播放。
每个文件都截取了原录像中的一段连续视口画面，以原速（1×）播放。

| Blender | Maya | 3ds Max |
| --- | --- | --- |
| ![三个背包在同一个 Blender 场景中逐步成形](docs/showcase/blender-modeling.gif) | ![Maya 中的三个背包通过原生网格操作逐步成形](docs/showcase/maya-modeling.gif) | ![3ds Max 依次构建三个背包](docs/showcase/3ds-max-modeling.gif) |
| 同一场景中的三路逻辑输入 · [MP4（4.2 秒）](docs/showcase/blender-modeling.mp4) | 从空场景开始的原生网格建模 · [MP4（16.2 秒）](docs/showcase/maya-modeling.mp4) | 逐个背包串行构建 · [MP4（14.7 秒）](docs/showcase/3ds-max-modeling.mp4) |

Blender 和 Max 串行录像构建的是 Alpine、Transit、Expedition，共 230 个部件。Max 每次点击在一个回调内执行八组原生建模操作，完成一只包。Maya 构建的是 Aegis、Kestrel、Nomad，共 41 个网格，建模过程中显示网格边线。彩色标记由场景工具绘制，桌面输入共用一套系统键鼠。

安装后的 Blender 配方生成 230 部件版本。Maya 与 Max 的批处理配方使用同一套 41 部件设计，方便比较。
[运行批处理配方](plugins/dcc-cua-computer-use/skills/dcc-backpack-modeling/references/rebuild.md) · [录制区间与素材来源](docs/showcase/README.md#modeling-recordings)。

### 纯 Computer Use 建筑建模演示（Antigravity + Gemini Neon Extra High + DCC-CUA + StageCut）

本演示在 **Google Antigravity** 中使用 **Gemini Neon (Extra High)** 调用 **`dcc-cua`** 与 **[StageCut](https://github.com/dcc-mcp/stagecut)** 录制完成：全程 **100% 纯 Computer Use** 操控 **Blender 5.1.1** 原生界面（零 `bpy` 脚本、零 `dcc-mcp-blender` 插件调用），仅靠受保护的原生键鼠、编辑模式曲面倒角、自动平滑及 360° 视口巡检完成复杂建筑体块与细节建模，并由 StageCut 以 Studio Backdrop 工作室背景、平滑镜头推拉与克制聚光灯渲染成片：

| 纯 Computer Use 建筑建模与 360°/布线巡检 | 多视角建模结果与参考图对比 |
| --- | --- |
| ![在 Antigravity 中由 Gemini Neon Extra High 调用 DCC-CUA 与 StageCut 录制的纯 Computer Use Blender 建筑建模演示](docs/showcase/blender-architecture-pure-cua.gif) | ![360° 多视角与参考图细节对比](docs/showcase/blender-architecture-pure-cua-360.webp) |
| **126 个曲面倒角编辑模式对象**（`157,330` 顶点 / `311,964` 三角面，`0` 报错）· [完整 StageCut 成片 MP4（43 秒）](docs/showcase/blender-architecture-pure-cua.mp4) | 纯桌面 UI 建模 + 360° 环视 + 线框布线校验 · [完整基准与 CI 报告](benchmarks/results/README.md) · [录制来源](docs/showcase/README.md#pure-computer-use-architectural-modeling-in-blender-antigravity--gemini-neon-extra-high--dcc-cua--stagecut) |

## Voxy 蜂群光标与自定义皮肤

`dcc-cua` 默认内置 DCC-MCP 专属 **Voxy（2.5D 细分默认立方体）** 伙伴形象，统一覆盖
Maya、Blender、3ds Max、Houdini 桌面窗口与 Chrome MV3 浏览器扩展（`browser-extension/chrome/swarm-overlay.ts`）。

### 核心特性（全开放可定制形象、动作与特效）

- **声明式动作编排（`motion`）**：无需重新编译 Rust，直接在 JSON 中切换 5 种待机动画（`orbital_hover`、`figure8_float`、`bouncy_hop`、`gentle_bob`、`still`）与 5 种完成庆祝动作（`confetti_hop`、`ring_burst`、`halo_spin`、`sparkle_rise`、`none`），并可自由调节悬浮幅度、跳跃高度、注视转头强度、眨眼间隔、点击弹跳力度与弹簧阻尼（`spring_omega`）。
- **声明式特效与状态信号绑定（`effects`）**：自由定制点击爆发粒子（`voxels` / `rings` / `sparks` / `stars` / `none`）、庆祝礼花配色与数量、完成徽章（`check_orb` / `star_orb` / `halo_ring` / `none`）、信号光环风格、标签胶囊配色，以及 **`impression_overrides`**（把 `sculpt`、`smooth`、`sim`、`render`、`click` 等任意状态或 DCC 修改器映射到自定义颜色、短徽章文本和尺寸缩放）。
- **自带透明 PNG 形象一键替换（`body_shape: "custom_sprite"`）**：任意工作室或开发者都可以直接放入自己的透明 PNG 吉祥物/Logo（支持单图 `idle` 或按心情切换 `work`/`look`/`happy`/`warn`），自动继承弹簧物理、待机/庆祝动画、挤压拉伸、视线水平翻转（`flip_with_gaze`）、点击特效与多 Agent 分裂缩放，原生 DCC 窗口与 Chrome 浏览器 1:1 同步生效。
- **原生兼容 OpenAI Codex 桌面宠物生态（`body_shape: "sprite_atlas"` 与 `codex:<id>`）**：直接零转换复用任意社区 **Codex Pet**（`~/.codex/pets/<id>/pet.json` + `spritesheet.webp`/`.png`，同时支持 v1 `8×9` 与 v2 `8×11` 16 方向视线帧），默认尺寸专为 CUA 鼠标灵巧比例调优（`scale: 0.98`，`mother_radius: 20`，`sub_agent_radius: 15`），并动态完整映射 **9 套 v1 + 2 行 v2 动作状态**：
  - `Row 0 idle`（待机）、`Row 1 move_right` / `Row 2 move_left`（水平/斜向疾跑）、`Row 3 wave`（入场/交接自动挥手或 `shy`/`wave` 动词）、`Row 4 happy`（完成跳跃）、`Row 5 warn`（异常/重试）、`Row 6 wait`（等待/审批/思考）、`Row 7 work`（活跃 DCC/浏览器工具态）、`Row 8 review`（审视/巡检）、以及 v2 `Rows 9–10`（16 方向顺时针 `look_at` 注视）。
- **多层动态状态粒子与交互特效**：高速移动自动产生渐隐速度尾迹微粒；`work` 呈现旋转发光能量彗星弧；`wait` 升级为 6 点渐变彗尾加载环；`review` 沿 `look_at` 方向显示聚焦准星；`wave` 弹出四角欢迎星光；`warn` 呈现双层琥珀警戒脉冲；`happy` 爆发带抛物线升腾感的彩色体素与四角星礼花；同时为 `sculpt`、`smooth`、`bevel`、`light`、`sim`、`render`、`mirror`、`array` 等 DCC 信号提供实时专属微粒反馈。
- **1K / 2K / 4K 分辨率自适应缩放与独立字体/光标调节**：基于 DPI 归一化逻辑视口高度（默认基准 `reference_height: 1080`）自动在 720p / 1K（1080p）/ 2K（1440p）/ 4K（2160p）屏幕间平滑适配光标与文字大小（绝不与系统 DPI 缩放重复叠加），并支持独立配置 `cursor_scale`（`0.5..2.5`）与 `font_scale`（`0.6..2.2`），原生桌面与 Chrome MV3 扩展同步生效。
- **跟随当前皮肤动态变色的呼吸边框（`--dock frame`，默认）**：Agent 操作期间默认隐藏右上角状态胶囊，沿用经典 4 边呼吸渐隐窗口边框，并自动跟随当前 Voxy / 自定义 PNG / Codex 宠物的 `palette.primary` ↔ `palette.secondary` 实时换色（需要顶部状态栏或 Hive 列表时仍可显式传入 `--dock hud` / `--dock feed`，纯光标用 `--dock off`）。
- **2.5D 视线与转头追踪（`look_at`）**：传入 `"look_at": [x, y]` 后，伙伴形象会明显转动正面与瞳孔，实时注视参考图、Maya NURBS 控制器滑块、Houdini 节点或浏览器搜索框。
- **多尺寸动态蜂群层级（`parent_id` + `radius`）**：从主代理 Mother（`radius: 28..34`）动态分裂出专项子代理（`18..22`）与微型侦察体素（`12..15`），尺寸通过弹簧平滑过渡。

### 统一配置体系（`$DCC_CUA_HOME/config.json`）与皮肤搜索路径

`dcc-cua` 采用业内标准的 **五级分层继承配置**（优先级从高到低，JSON Schema 见 [`docs/schemas/cua-config-v1.schema.json`](docs/schemas/cua-config-v1.schema.json)）：

1. **CLI 参数**：`--skin`、`--config`、`--skin-dir`、`--codex-pet-dir`、`--cursor-scale`、`--font-scale`、`--dock`、`--cursor-style`、`--adaptive-resolution` / `--no-adaptive-resolution`、`--reference-height`
2. **环境变量**：`DCC_CUA_HOME`（默认 `~/.dcc-cua`）、`DCC_CUA_CONFIG`、`DCC_CUA_SKIN_JSON`、`DCC_CUA_SKIN_PATH`、`DCC_CUA_SKIN`、`DCC_CUA_SKIN_PATHS`（Windows 用 `;`、Unix 用 `:` 分隔）、`DCC_CUA_CODEX_PETS_DIR`、`DCC_CUA_CURSOR_SCALE`、`DCC_CUA_FONT_SCALE`、`DCC_CUA_ADAPTIVE_RESOLUTION`、`DCC_CUA_REFERENCE_HEIGHT`、`DCC_CUA_DOCK`、`DCC_CUA_CURSOR_STYLE`
3. **工作区配置**：`.dcc-mcp/cua-config.json`（及快捷皮肤 `.dcc-mcp/cua-skin.json`）
4. **用户 Home 统一配置**：`$DCC_CUA_HOME/config.json`（默认 `~/.dcc-cua/config.json`，自动搜索 `$DCC_CUA_HOME/skins/` 与 `$DCC_CUA_HOME/pets/`）
5. **内置兜底默认值**：`voxy` 皮肤、`dock: "frame"`、`cursor_scale: 1.0`、`font_scale: 1.0`、`adaptive_resolution: true`（`reference_height: 1080`）

通过全新 `dcc-cua config` 子命令直接管理配置、搜索路径与皮肤列表：

```powershell
# 初始化 ~/.dcc-cua/config.json 与 ~/.dcc-cua/skins/
dcc-cua config init

# 保存默认皮肤、光标/字体缩放倍率与团队共享皮肤搜索路径
dcc-cua config set --skin codex:boba --cursor-scale 1.05 --font-scale 1.10 --add-skin-dir D:\studio\cua-skins

# 查看最终生效配置以及每个字段的来源（cli / env / workspace / home / default）
dcc-cua config show

# 列出所有内置预设、搜索路径中的自定义皮肤及已安装的 Codex 宠物
dcc-cua config skins
```

### 内置动画与自定义 Agent 皮肤包（托管于 `dcc-buddy`）

内置动画皮肤包（`voxy`、`mint`、`ember`、`violet`、`blueprint`、`orb`、`prism`、`hexie`、`nody` 以及示例 PNG 吉祥物 `custom-agent-sprite`）随 [`dcc-buddy`](https://github.com/dcc-mcp/dcc-buddy) 分发：

| 预设别名 | 形态与风格 |
| --- | --- |
| `voxy`（默认） | `voxy_subd` — 品牌青蓝 2.5D SubD 立方体，`orbital_hover` + `confetti_hop` |
| `mint` | `voxy_subd` — 翡翠薄荷工作室配色，3 枚环绕体素 |
| `ember` | `voxy_subd` — 暖橙熔炉主题，`bouncy_hop` + `sparks` + `sparkle_rise` |
| `violet` | `voxy_subd` — 暗色赛博紫 + 霓虹青护目镜，`halo_spin` + `stars` |
| `blueprint` | `voxy_subd` — 低细分 CAD / Maya 蓝图立方体，`corners` 框线 + `ring_burst` |
| `orb` | `orb_bot` — 发光 AI 悬浮球体，`figure8_float` + `ring_burst` + `halo_ring` |
| `prism` | `diamond_prism` — 切面 FX 晶棱，`gentle_bob` + `sparkle_rise` + `star_orb` |
| `hexie` | `hexie_protocol` — MCP 协议六边形 + 牵引顶点节点 |
| `nody` | `nody_bezier` — 贝塞尔水滴节点 + 双切线手柄 |
| *（文件路径）* | `custom_sprite` — 社区自带透明 PNG Agent 示例（`Kitsune Bot`） |

### 30 秒替换成你自己的 Agent 形象、动作与特效

1. **一条命令从任意透明 PNG 生成专属 Agent 皮肤包**（自动内嵌 Base64 并完成校验）：
   ```powershell
   python skills/cua-skin-authoring/scripts/init_skin.py `
     --id "studio.my-agent" --name "My Studio Bot" `
     --from-image path/to/my-agent.png `
     --idle bouncy_hop --celebrate sparkle_rise --burst stars --done-badge star_orb `
     --output .dcc-mcp/cua-skin.json
   ```
   *（也可用 `--template voxy|orb|prism|hexie|nody` 生成参数化模板，并参考
   [`docs/schemas/swarm-skin-v1.schema.json`](docs/schemas/swarm-skin-v1.schema.json)
   与 [`skills/cua-skin-authoring/SKILL.md`](skills/cua-skin-authoring/SKILL.md) 定制 `motion`、`effects` 和 `impression_overrides`。）*
2. **校验皮肤合规性**：
   ```powershell
   python skills/cua-skin-authoring/scripts/validate_skin.py .dcc-mcp/cua-skin.json
   ```
3. **通过以下 4 种方式注入或配置皮肤（优先级从高到低）**：
   - **CLI 参数**：`dcc-buddy daemon --skin path/to/my-agent.skin.json`（或简写 `--skin orb`）
   - **Protocol v2 事件流**：`dcc-buddy emit --session lead --role lead --status busy --detail "Working"`（或向 `dcc-buddy daemon --stdio` / `\\.\pipe\dcc-buddy-v1` 写入 JSONL）
   - **环境变量**：`DCC_CUA_SKIN`（预设别名或文件路径）、`DCC_CUA_SKIN_PATH` 或内联 JSON `DCC_CUA_SKIN_JSON`
   - **项目/全局配置文件**：将校验通过的皮肤放入项目根目录 `.dcc-mcp/cua-skin.json` 或用户目录 `~/.dcc-mcp/cua-skin.json`
4. **浏览器扩展自动化配置与换肤**：运行
   `python scripts/setup-browser-extension.py --mode isolated-launch --skin path/to/my-agent.skin.json`，即可在干净隔离的 Chrome 实例中自动加载 MV3 扩展并同步你的自定义 Agent 形象（不传 `--skin` 时由 `dcc-buddy` 统一管理）。

项目最初来自 `dcc-mcp-core`，现在由独立仓库维护通用的 Host 协议、安全边界和
平台能力。`dcc-mcp-core` 是它的使用方，而不是运行时依赖。发布包内只有一个
`dcc-cua` 可执行文件，不需要额外安装或分发 `cua-driver`。

> 本文帮助中文用户完成安装、Profile 选择和常用控制。完整 CLI 参数、Host IPC
> 方法和协议细节以[英文 README](README.md)为准；命令、字段名和稳定 ID 不翻译。

本地 IPC、stdio、桌面权限与远程接入的边界见[桌面连接说明](docs/desktop-connections.md)。
`--endpoint` 接受本地管道或 socket 路径，不接受远程服务 URL；MCP 握手成功不代表桌面已可控。

## 连接、任务与观察引用的生命周期

自动化全程保持同一个 `dcc-cua mcp-server` stdio 连接：`start_task` →
`dcc_cua_task_call`（先 `snapshot`，再 `execute_action`，按需重新观察）→
`stop_task`。`task_id` 仅属于创建它的 MCP 连接；观察 ID、不透明元素 token、
浏览器 ref 和窗口状态 token 只属于对应任务会话，并且必须仍然有效。
任务停止、过期、断线或重连后都不能复用旧引用，也没有跨连接 resume token。
重连后必须创建新授权任务并重新观察。`manifest.connection_lifetime` 提供机器可读契约。
`task_not_found` 仅表示当前连接没有该任务，并不证明它存在于其他连接；
`task_stopped` 和 `task_expired` 要求创建新任务。

每次单独调用 CLI 都创建独立运行时会话，即使 `--session`、PID 和窗口 ID 相同。
`snapshot` 返回的不透明 `element_token` 不能带到下次 `act` 使用。
当前一次性 `act` 已经会在命令内部重新观察、执行动作并返回后续观察；
`element_index` 针对新树重新解析，界面变化时可能对应不同元素，坐标也针对新截图映射。
如果必须消费刚才查看的精确观察引用，请使用持续连接的 MCP 任务循环。
收到 `stale_observation` 后在原活动任务内重新观察并判断，不要盲目重试输入或扩大目标。

常驻 Host 进程不等于跨连接共享会话。每次 `host-call` 都会新建并关闭连接；
`host-ensure` 只确保进程可用，不授予输入权限，也不创建或转移任务授权。
`host-jsonl`、`host-batch` 和 `LogicalTaskSession` 可以维持各自的连接，
仍须遵守 Host 请求格式及适用的可信授权要求。

`dcc-cua tools` 列出的是驱动工具，不是 Host IPC 方法：

- `start_session` 不是合法的 `host-call --method`。
- Host 使用带 `session_id` 和 `TaskGrant` 的 `open_session`；后续
  `get_window_state` 要求同一连接的 `session_id`、`task_grant_id` 和返回的
  `window_capability`，不能用 `pid`、`window_id` 和 `session` 标签代替。
- Agent 通常应在同一 `mcp-server` 连接调用 `start_task`，再通过
  `dcc_cua_task_call` 传入 `method="get_window_state"`、`params={}`；桥接层负责绑定私有凭据。

一次性 Host 错误仅输出白名单代码和固定指引：`invalid_request` 表示方法、参数或请求校验失败，
`session_not_found` 表示当前连接没有该会话，`task_authorization_required` 表示缺少可信授权。
再次启动 Host 不能修复这些生命周期或授权错误。

## 安全契约

- 所有窗口操作必须绑定精确的 PID、窗口 ID 和标题范围，Agent 不能扩大目标。
- 每次修改操作都需要新的 observation ID；操作后必须重新观察并独立验证结果。
- 文本、按键、拖拽和坐标输入都有边界限制；目标应用身份缺失或不可读取时会拒绝控制，
  并通过一套共享的纵深防御策略拒绝已知终端、命令解释器、认证、密码与安全应用身份。
- Windows 物理 `Escape` 和跨平台 `interrupt_all` 会停止 Host 中的活动连接。
- Windows、Linux 和打包后的 macOS Host 都提供可见且不截获点击的控制指示。
  是否排除在截图之外取决于捕获后端：精确窗口捕获会排除指示层，Windows 的
  verified-visible 桌面 `BitBlt` 回退可能包含安全横幅或边框。指示层仅用于安全提示，
  不能作为目标内容或操作证据。
- Cloudflare 等真人验证、安全确认、账号、购买和下载边界需要可信人工确认授权；
  Profile 只声明路由，不能绕过网站或操作系统的安全策略。

即使 Agent 获得完整访问权限，上述精确窗口、最新观察和可信确认边界仍然有效。
完整访问允许 Agent 在授权窗口中使用点击等输入能力，不代表可以静默处理真人验证。

## 架构与集成边界

主要 crate 的职责如下：

| crate | 职责 |
| --- | --- |
| `dcc-cua-core` | 作用域、观察、策略、会话、执行边框/捕获隔离与 Windows 物理 Escape 边界 |
| `dcc-cua-host` | 长生命周期、版本化 IPC、请求路由与非阻塞 `dcc-buddy-client` 遥测桥接 |
| `dcc-cua-client` | 供 `dcc-mcp-core` 等调用方复用的 Host 客户端 |
| `dcc-cua-browser` | 精确窗口浏览器绑定、CDP 操作和受限文件传输 |
| `dcc-cua-semantic-profiles` | 应用选择器、语义表面、目标、路由和回退声明 |
| `dcc-cua-cli` | 组合工作区能力的单一命令行入口 |

应用专用适配器位于本工作区之上。DCC 操作应优先使用 Maya、Houdini、Unreal 等
应用的 typed API，再使用 `dcc-cua` 的精确窗口语义或视觉控制。浏览器流程应走
`dcc-cua` 的 `browser_dom` 路由，不要替换成 in-app Browser skill。

一个逻辑任务应复用同一条 Host 连接和同一个 `open_session`。窗口会话默认空闲
15 分钟后停止，也可通过 `idle_timeout_ms` 设置 1 秒到 24 小时的边界；每次通过
授权的会话请求都会续租。嵌入方可直接使用
`dcc_cua_client::LogicalTaskSession`，由它统一注入该任务私有的 session、grant 和
window capability，避免跨任务误用。

浏览器以 CDP 为默认 provider。只有 CDP 不可用，或必须控制用户已登录且明确配对
的标签页时，才选择可选扩展：

```powershell
dcc-cua browser-extension plan --browser chrome --extension-id PUBLISHED_ID --cdp-state unavailable
dcc-cua browser-extension install-native-host --browser chrome --extension-id PUBLISHED_ID
```

该安装命令只为精确的已发布扩展 ID 注册 Native Messaging Host，不会静默旁加载
扩展。普通用户应在对应商店条目正式上架后，从商店安装签名扩展并授权，再点击目标
标签页上的扩展图标完成配对。GitHub Release 有 ZIP 不代表商城已上架。

开发者如果从 Downloads **加载已解压的扩展程序**，Chrome 只会重新读取那个目录，不会替换成商城版。
`dcc-cua browser-extension update --browser chrome --check` 查询的是默认托管目录，不是浏览器内存中的版本；
请对照扩展详情里的加载路径和版本。迁移及重新配对见[插件更新指引](browser-extension/chrome/README.md#which-installation-gets-updated)。

Agent 随后在原有逻辑任务会话上调用
`browser_extension_status` 和 `browser_extension_call`；权限、来源、身份、配对或
协议失败后不得静默切回 CDP。

**已授权的浏览器表单**：给任务绑定具体窗口、已配对标签页、来源和动作；不要只凭标题匹配。对可见性变化或重渲染，重新观察控件再操作，不复用旧引用。扩展填值后的 `field_readback: matched` 只表示当时字段吻合，不表示网站已保存。把「填入字段」「保存同一条目」「审核或公开」分开验证。若恢复窗口后仍未获系统前台焦点，只能核对状态或交还用户，不能换一路输入来绕过拒绝。见[表单自动化与回执](browser-extension/chrome/README.md#automating-a-signed-in-form)。

## 独立语义 Profile

`dcc-cua-semantic-profiles` 当前内置 `ue`、`maya` 和 `fab`。Profile 是声明式的
路由和词汇契约，不是自动化脚本：它不会启动应用、自动切换回退、执行操作或证明
结果。Core 和 Host 仍负责窗口作用域、观察、授权、输入和验证。

| 字段 | Agent 应如何理解 |
| --- | --- |
| `selectors` | 候选应用、窗口或 URL 身份；对象之间是 OR，对象内部约束是 AND |
| `surfaces[]` | 稳定任务区域，例如 `outliner`、`dialog`、`launcher_download` |
| `targets[]` | 稳定意图词汇；`supported_actions` 是允许列表，不是执行指令 |
| `fallback` | 指向其他 `profile_id`/`surface_id`；切换后必须重新发现、绑定和观察 |
| `settings` | 默认 locale、首选路由、对话框风格和破坏性操作确认策略 |

路由所有权必须明确：

| 路由 | 执行方 |
| --- | --- |
| `accessibility` | Profile CLI；仅在一个最新的真实元素精确匹配时操作 |
| `unreal_typed_api` | Unreal 适配器或 Skill |
| `browser_dom` | 已绑定精确浏览器的适配器 |
| `os_native_dialog` | 平台原生对话框控制路径 |
| `visual_fallback` | `dcc-cua` 的最新精确窗口视觉观察 |

### 多语言规则

Profile 使用 BCP-47 locale 标签维护可见文本别名。所有语言别名都参与匹配，Agent
不需要先猜测 UI 语言；`dcc-cua profiles` 会通过 `supported_locales` 暴露覆盖范围。

- `default_locale` 标记未带 locale 的已有别名。
- `localized_names` 和本地化窗口标题只保存用户可见文本。
- `profile_id`、`surface_id`、`target_id`、role、action 和 automation ID 必须稳定，
  不随语言翻译。
- 匹配会压缩空白并执行 Unicode 小写转换。
- 只包含 `window_title_contains` 和 `names` 的旧 Profile 仍然有效。

Agent 应按以下顺序使用 Profile：

1. 运行 `dcc-cua profiles`，查看 `supported_locales`，再用
   `dcc-cua profile --id ID` 检查候选 Profile。
2. 用 `dcc-cua list --on-screen` 发现真实 PID 和窗口 ID，并绑定精确身份。
3. 选择 surface 和稳定 target ID；本地化名称只用于匹配当前 UI。
4. 根据 surface 的 `route` 分发；`profile --action` 只执行 `accessibility` 路由。
5. 遇到 `fallback` 时重新发现、绑定、观察和验证，不能沿用旧窗口状态。
6. 每次修改后重新观察，并验证业务状态；输入已送达不等于任务成功。

例如，UE 编辑器内 Fab 下载不可用时，`ue/fab/download` 会声明回退到
`fab/launcher_download`。Agent 必须重新绑定 Epic Games Launcher；账号、购买、
Cloudflare 验证和安全确认仍需人工授权。

查看 Profile 不需要启动 DCC：

```powershell
dcc-cua profiles
dcc-cua profile --id maya
dcc-cua profile --profile-file C:\profiles\maya-studio.json
```

`dcc-cua profiles` 默认只列出可用的内置和已安装 Profile。使用 `dcc-cua
profiles --state invalid` 可检查被拒绝的安装包及其路径、校验原因和修复提示；仅在
需要一次性审计可用与无效条目时使用 `--state all`。

发现窗口后，按稳定 target 查询或执行一个 accessibility 操作：

```powershell
dcc-cua list --app maya.exe --on-screen
dcc-cua profile --id maya --pid $pid --window-id $hwnd --surface home --query new_scene
dcc-cua profile --id maya --pid $pid --window-id $hwnd --surface home --query new_scene --action click --activate
```

发布包还包含两个独立 Agent Skill：

- [`cua-cli`](skills/cua-cli/SKILL.md)：默认通用 dcc-cua 路由。复杂 DCC、浏览器、表单和后台控制任务会自动使用有界决策程序，隔离任务可并行执行，共享原生焦点的任务串行执行，并保留验证证据和可恢复检查点。
- `skills/cua-profile-authoring`：官方及用户自定义 Profile 的编写规范。

相关步骤复用同一 DCC 进程和文档。任务会区分附加到现有 PID/HWND 与运行时创建实例，并在后续观察、重试和恢复中持续使用该精确绑定；重试不会启动新的 GUI，启动新目标属于任务明确范围内的独立决策边界。

## 常用 CLI

需要在新启动的 Linux 应用中使用鼠标时，可使用[独立 X11 桌面和 StageCut 窗口实录](docs/private-x11-workflow.md)。
Windows 上已有的窗口可继续使用[后台控件操作](docs/background-and-headless-automation.md)，无需移动用户鼠标。

开发环境可用 `cargo run -p dcc-cua-cli --` 替换下面命令中的 `dcc-cua`：

```powershell
dcc-cua manifest
dcc-cua doctor
dcc-cua doctor --route visual
dcc-cua apps
dcc-cua list --app maya.exe --on-screen
dcc-cua snapshot --pid 4242 --window-id 123456 --output before.png
dcc-cua snapshot --pid 4242 --window-id 123456 --pixels-only --output game.png
dcc-cua accessibility --pid 4242 --window-id 123456
dcc-cua click --pid 4242 --window-id 123456 --element-index 12
dcc-cua type --pid 4242 --window-id 123456 --text "hello" --focused
dcc-cua snapshot --pid 4242 --window-id 123456 --output after.png
dcc-cua verify --pid 4242 --window-id 123456 --expect-json '[{"window":{"exists":true}}]'
dcc-cua clipboard-write --pid 4242 --window-id 123456 --text "bounded text"
dcc-cua clipboard-read --pid 4242 --window-id 123456 --include-text
dcc-cua interrupt-all
dcc-cua update --check
dcc-cua update --apply
```

常规 CLI 命令会在后台检查新版本。发现当前平台有更新包时，CLI 会在 stderr
显示版本号和更新命令。MCP 客户端可在初始化说明里收到同样的提示。
检查结果缓存 24 小时，失败后一小时重试。设置 `DCC_CUA_NO_UPDATE_CHECK=1`
可关闭自动检查和提示。

`dcc-cua update --check` 会立即查询发布版本。确认更新可运行
`dcc-cua update`，自动化可用 `dcc-cua update --apply`。
更新会校验平台包的 SHA-256，再更新主程序及平台配套组件。成功升级后，
安装目录中的 `.dcc-cua-previous.zip` 只保留上一版运行时及其配套组件，包括
当时已安装的 SDK。重装同版本沿用这份备份，自建备份单独保留。
包含官方 `dcc-cua` 路由 Skill 的发行版，也会同步刷新
用户和当前项目的 Agent Skill 目录中已安装的副本。多个 Agent 共用的目录只刷新一次，
额外的自定义文件和版本更高的 Skill 会保留。后续更新只清理发布包已移除、且仍匹配
旧清单校验值的文件。没有清单的旧安装会保留其额外文件。重装当前版本可修复安装并重试 Skill
刷新。Windows 更新前关闭受影响的客户端，更新后重新连接并开启新的 Agent 会话。

发布包只提供 `dcc-cua` 一个可执行入口，CLI 与 MCP 共用运行时。
Windows MSVC 构建保留 Console 子系统，并嵌入 detached 控制台分配清单；
该无自动控制台分配策略要求 Windows 11 24H2（build 26100）或 Server 2025 及以上。
旧版 Windows 或非 MSVC 构建需要客户端在创建进程时设置 `CREATE_NO_WINDOW`，
不能依赖启动后隐藏窗口。此限制不影响原有 CLI 命令、STDIO 管道或任务授权。
更新器只校验并替换 `dcc-cua`，保留并发锁及失败恢复文件，不终止客户端，
也不自动删除历史配套文件。Windows 更新前关闭受影响客户端，更新后重新连接。

`snapshot`、`act`、`verify`、`clipboard-read` 和 `clipboard-write` 接受同一组
`--app`、`--pid`、`--window-id`、`--title` 窗口选择器。多个选择器按 AND 同时校验；
重复冲突、缺失或为零的原生身份、零匹配、多匹配，以及 PID/HWND/title 漂移都会在
变更或剪贴板回读前 fail closed。优先复用 `list` 返回的 PID/HWND，并在动作前重新截图。

`act` 成功回执只证明受限输入已送达，不证明应用状态已按预期改变。验收变更时必须要求
`post_snapshot` 成功，并校验树/值、像素或应用自身状态确实变化；
`window.exists=true` 只证明窗口仍存活。`clipboard-write` 的成功回执也不是后置条件：
对于非敏感、受限的测试值，应使用同一精确绑定的 `clipboard-read --include-text` 做值比较，
或验证应用中粘贴后的值/状态，且不得暴露私人剪贴板内容。

`manifest` 是供 Core 和独立调用方使用的稳定机器入口，包含平台、协议、能力、端点、
图像传输和推荐启动参数，并明确声明不需要单独 driver。若同一应用有多个窗口，操作时
必须传入 `--pid` 和 `--window-id`。优先使用观察结果中的 `element_token` 或
`element_index`，自绘界面才使用坐标。窗口像素动作使用最新精确窗口截图内的非负局部
坐标；UIA 元素 `bounds` 标记为 `virtual_desktop`，桌面动作则使用可为负数的虚拟桌面
绝对坐标，因此无需为了操作左侧或上方显示器而移动用户窗口。携带 x/y/path 的窗口动作
必须同时传入 `--observation-width` 和 `--observation-height`，值取自生成坐标的那次
`snapshot.coordinate_space`；缺少任一尺寸会在 session 启动前拒绝动作。

单次 CLI 命令会把正常的结构化成功或错误信封写入 stdout。命令错误保留非零退出码，
并且只输出一个 JSON 信封，因此 stdout 管道、重定向和命令替换无需合并 stderr 即可
解析失败。stderr 仅用于固定且安全的进程诊断，例如内部 panic 或 stdout 管道不可用；
它不会重复输出命令信封。公开错误码只来自有界的本地类别，消息文本固定；原始命令或
选项文本、错误字符串、路径、参数、token 和远端 payload 都不会复制到单次命令信封。
长时间运行的 `host-jsonl`、Native Messaging 和 MCP 命令继续使用各自协议规定的 stdout
帧格式。

在 Windows 上，对于 accessibility provider 缺失或无响应的自绘窗口，使用
`snapshot --pid PID --window-id HWND --pixels-only`。该显式模式不会启动
accessibility provider，只会捕获指定 PID/HWND；发布前后会复核窗口身份、原生边界、
DPI、可见性、遮挡和 capture generation。窗口移动、缩放、PID/HWND 复用、最小化、
隐藏、跨窗口替换都会 fail closed。部分遮挡会使用精确窗口裁剪，并将已证明的遮挡区域
填充为不透明黑色。provenance 会返回遮挡证明失败信息和 redacted rectangles。坐标输入
要求目标点无遮挡，支持后台语义 provider 的动作可以继续执行。绝不会返回或裁剪整桌面截图。
普通 snapshot
遇到 typed bounded accessibility timeout 时可安全降级到同一精确窗口捕获路径，但
provenance 会标记为 `accessibility_timeout_degraded`；显式模式标记为 `pixels_only`。
macOS 与 Linux 的 manifest 不会广告 `runtime.exact_window_pixels` 或对应 Host capability，
该路由在这些平台会返回 `BackendUnavailable`。
provider 缺失则标记为 `accessibility_unavailable_degraded`，不会误报成 timeout。

独立的 `accessibility` 命令会区分“自绘窗口没有可用的语义 provider”和“provider 或
worker 运行失败”。前者返回 `no_accessibility_provider`，并明确说明该窗口类不可通过
重试获得语义树，调用方应改用 `snapshot --pixels-only`，再结合 OCR 或其他感知层。
`backend_unavailable` 仍表示 provider 或后端执行失败，不能据此断言该窗口类永久不支持
accessibility。

对于打包后的 Unity Player，推荐从仓库中的
[`examples/profiles/unity-runtime`](examples/profiles/unity-runtime) 示例包开始。未改造的
发布版继续使用精确窗口像素、`zoom` 与 `live_observation` 路径；开发者自有或测试构建可
显式嵌入默认关闭的只读 companion，通过 `profile-state` 提供活动 uGUI/UI Toolkit 控件的
标签与 render-pixel 矩形。必须按实际产品修改 executable selector，并且只有 companion
返回的 PID/HWND 与当前 DCC-CUA 绑定完全一致时才能接受该语义状态。companion 不包含
action endpoint；所有输入、授权与操作后验证仍由精确窗口 Host 负责。不得向第三方构建
注入该组件，也不得用于绕过安全控制。

成功的窗口 `snapshot` 会返回独立的 `coordinate_space`。其中 `width`/`height` 直接来自
编码 PNG 的 IHDR，表示 `--output` 实际写入图像的像素尺寸，而不是应用 render target
尺寸。若图像点为 `(x, y)`，`window-state` 的设备像素边界为 `bounds`，对应屏幕点为
`screen_x = bounds.x + x * bounds.width / observation_width`、
`screen_y = bounds.y + y * bounds.height / observation_height`。`window-state` 已是设备像素，
包含最大化窗口边框和负坐标显示器；不得再次乘以
`screen-size.structuredContent.scale_factor`，否则会造成二次缩放。

当 `snapshot --activate` 收到带有 `background_delivery_viable: true` 的类型化
`foreground_activation_refused` 错误时，会保持原有精确 PID/HWND session 并直接执行后台
截图，不再丢弃可用观察。成功结果会返回
`activation.status: "refused_fallback_background"`，且 activation receipt 中
`degraded: true`。若缺少后台可行性证明、激活超时或出现其他激活错误，仍会失败关闭。

Windows 前台坐标点击会在 `SendInput` 前立即重新校验精确 PID/HWND。若尚未发送任何输入
就丢失前台，dcc-cua 最多执行一次有界前台重获；delivery receipt 会返回
`activation_attempts`、投递前后实际前台 HWND/PID，以及精确的插入事件计数。输入一旦
开始就绝不重复点击；若完整投递后前台发生变化，结果会保留成功的物理投递、标记
`effect: "unverifiable"`，并要求调用方重新观察。

`doctor` 默认继续执行严格的完整健康检查。对于 Houdini、Unreal 等自绘 DCC 界面，
可用 `doctor --route visual` 单独验收精确窗口枚举、WGC 截图和受限坐标输入；输出仍会
保留 UIA 降级信息，并分别报告 `full`、`visual`、`semantic` 三条路由，避免一个挂起的
UIA provider 错误阻断健康的视觉控制路径。
Windows 全局 UIA 枚举超时时，如果 UIA 权限仍有效，`semantic` 会明确报告为降级的
`exact_window_uia_fallback`；该路径仍强制精确 PID/HWND 和 fresh observation。

元素索引和 token 只属于生成它们的那一次无障碍快照，不能与像素快照、其他后端、
其他窗口或旧持久会话的索引/token 混用。友好的语义 CLI 命令会先获取最新无障碍
快照，再把索引绑定为当前 token 后投递。

Windows 后台 UIA 动作可能已经成功，但系统拒绝恢复原前台窗口，或原窗口在动作中
消失。此时结果仍为成功并带有 `action_executed: true`，恢复失败单独记录在
`foreground_restore.success: false`。后台 UIA receipt 还会报告
`focus_mutation_attempted`、`foreground_changed` 和 `cursor_moved`。调用方应重新观察并验证
应用状态。
UIA worker 脚本通过私有 stdin 管道直接加载，不再写入同用户可修改的临时文件，也不再
使用 `ExecutionPolicy Bypass`。readiness、请求和响应都携带并校验协议版本；PowerShell
中的策略分级、敏感目标和 stale fence 判定由夹具驱动的行为测试覆盖。

Windows 后台语义 UIA 动作仅在满足严格条件时接受属于不同渲染进程的 UIA 后代元素：
该元素必须位于已选定顶层窗口的原生子窗口层级内，进程映像必须为
`msedgewebview2.exe`，渲染进程 HWND 必须可见且根窗口仍为已选顶层窗口，元素必须
在屏幕内且边界有效。观察时的进程 ID 和原生 HWND 会纳入元素 fence，因此陈旧或
被重新挂接的元素会被拒绝。这是限定范围的 WebView2 支持，不是通用跨进程例外；
分离窗口、未知渲染进程、覆盖层、原始坐标回退以及无法验证的 DPI 或边界仍不受支持。

单次窗口操作会尝试生成新的操作后截图。如果输入已执行但截图失败，结果会返回
`action_was_executed: true`，调用方不得盲目重试。完整命令和参数见
[CLI 参考](README.md#cli)。

## Host IPC

终端脚本可以通过 `dcc-cua task-jsonl` 调用已打包的任务服务。保持进程打开，
每行发送一个 `{id,name,arguments}` 对象，响应使用同一个 `id` 返回工具结果或协议错误。
该入口与 `dcc-cua mcp-server` 共用任务服务，并初始化连接诊断与浏览器 provider 发现。

```powershell
'{"id":1,"name":"dcc_cua_metrics","arguments":{}}' | dcc-cua task-jsonl
```

窗口任务先调用 `start_task` 绑定确切目标与有限动作范围，在同一连接中通过
`dcc_cua_task_call` 复用返回的任务 ID，结束时调用 `stop_task`。任务、观察和不透明引用
都属于创建它们的连接。读取 `result.structuredContent` 前检查 `result.isError`。
`dcc_cua_task_call` 支持 `response_projection: "structured_only"`，默认值为 `full`。
两种投影共用授权、前台检查、中断和清理流程。

完整原生输入示例可在仓库中运行，它会创建临时 Blender 文档并验证模型与骨骼结果。

```powershell
python scripts/test_blender_workflows.py --entry task-jsonl --binary /path/to/dcc-cua --blender /path/to/blender --terminal-snapshot --response-projection structured_only --report terminal-plan.json
```

同一入口支持 `--pointer-sequence` 与 `--checkpoint-resume`，报告记录实际入口和响应投影。
`task-jsonl` 使用随二进制打包的任务服务与受限 Host 生命周期。
直接使用下列 Host IPC 命令时，先用 `host-ensure` 确保常驻 Host 可用。
该命令仅准备进程，任务仍需通过原有范围与授权检查。

多步骤 Agent 应复用一个持久 Host 连接，让同一 PID/窗口 ID 保持控制指示、会话和
observation fence：

```powershell
dcc-cua host --stdio
dcc-cua host-ensure
dcc-cua ping
dcc-cua host-call --method list_apps --json '{}'
dcc-cua host-jsonl --output-dir artifacts
```

`dcc-cua-client` 是 `dcc-mcp-core` 的直接嵌入路径：

```rust,no_run
let mut host = dcc_cua_client::HostClient::connect_default("dcc-mcp-core").await?;
let response = host.request("list_windows", serde_json::json!({})).await?;
let stopped = host.interrupt_all().await?;
```

每个连接先执行 `hello`；请求使用 `request_id` 关联响应，图像可通过共享内存或二进制
附件传输。修改请求保持串行，无状态发现请求可做有界并行。Host 不自动重放失败请求；
重启后必须重新打开会话并获取新观察。完整方法、grant、JSONL 和协议限制见
[Host IPC 参考](README.md#host-ipc)。

需要标准 MCP 工具结果的消费端可以显式传入 `--response-format mcp`。此时每行响应
包含 `content`、`structuredContent` 和 `isError`，窗口、桌面、操作后、浏览器以及
原生工具返回的图像附件会提升为 MCP 原生 `image` content。默认 `host` 格式保持不变；
该选项只投影 Host 响应，不会把 JSONL 传输伪装成完整的 MCP JSON-RPC Server。

## MCP 自动化任务

`dcc-cua mcp-server` 把已连接的 Agent Host 视为用户授权边界；IDE、Agent 沙箱和权限
策略负责是否允许调用。MCP 层不再重复显示授权卡，也不再要求 Windows Hello、PIN、
实体按键序列或任何额外确认。Agent 一次调用 `start_task` 即可声明精确 PID/HWND 或
受控浏览器目标、允许的方法和动作范围；运行时会在进程内生成短期 task lease 并返回
`provider`、运行时版本、PID 与 HWND。后续 `dcc_cua_task_call` 仍会校验目标、范围、
有效期、停止状态、新鲜观察和动作后状态，因此移除的是重复的人机门禁，而不是精确绑定
和验证契约。完整边界见[插件说明](docs/agent-plugin.md)与
[Agent Host 自动化 ADR](docs/adr/0028-delegate-task-authorization-to-agent-hosts.md)。

## 开发门槛

Windows 的 `vx.toml` 固定 MSVC 14.44、Spectre 缓解库和 Windows SDK 环境。
工作区使用 Hakari 统一四个构建目标的依赖 feature，同时保持 target/host 图隔离。

```powershell
vx cargo install cargo-nextest cargo-hakari --locked
vx cargo hakari generate --diff
vx cargo hakari manage-deps --dry-run
pwsh -NoProfile -File scripts/check-rust-layout.ps1
vx cargo fmt --all -- --check
vx cargo nextest run --workspace --all-targets --locked
vx cargo test --workspace --doc --locked
```

可选的真实 GUI E2E：

```powershell
vx cargo nextest run --locked -p dcc-cua-e2e --features gui-e2e --no-run
pwsh -NoProfile -File scripts/run-gui-e2e.ps1 -Binary target/debug/dcc-cua.exe
```

## CI/CD 与发布

PR 和 `main` 推送共用变更判断。只改 README 或文档时执行轻量文本检查。只改扩展
源码时运行扩展测试。原生代码按平台和共享协议选择检查，混合改动取并集。发布版本、
构建输入、未知改动及手动运行保留完整验证。发布前会核对原提交实际成功的任务，
包括两种 Mac 架构和三个平台的 Blender 测试，轻量检查不能作为发布凭据。

若首次主分支 CI 或 Blender 运行中仅有一个 Mac 任务未获分配，可用
`python scripts/retry_macos_ci.py --run-id RUN_ID --source-sha FULL_SHA` 只读检查。
加 `--apply` 可在原运行中重试该任务和依赖它的任务。已启动、混有其他失败或已重试
的任务会被拒绝。验证通过后，空草稿使用 Release 恢复入口。已有完整原生附件的草稿
使用 Resume native publication，并提供原始产物凭据。

完整 CI 在 Windows、Linux 和 macOS 上检查代码布局、格式、工作区测试、锁定 release
构建和真实发布二进制 E2E。发布归档包含 单个 `dcc-cua`、assets、Skills、
英文/简体中文 README 以及项目和上游许可证。

原生发布契约为每个支持的 Rust target 提供一份归档、SHA-256 sidecar 和安装 manifest：

| 平台 | 发布 target | GitHub runner |
| --- | --- | --- |
| Windows x64 | `x86_64-pc-windows-msvc` | `windows-latest` |
| Linux x64 | `x86_64-unknown-linux-gnu` | `ubuntu-latest` |
| macOS Apple silicon | `aarch64-apple-darwin` | `macos-15` |
| macOS Intel | `x86_64-apple-darwin` | `macos-26-intel` |

新建 tag、该 tag 解析到的 commit、构建 HEAD 和 GitHub Release target 必须绑定同一
commit。每个 target 只构建一次，完整资产集合随后绑定到一个 workflow artifact ID
和内容 digest；恢复时保留原 tag 和发行身份，已有附件不得覆盖。
每个消费 job 都先校验 exact raw workflow artifact ZIP 的真实 SHA-256，再解包使用；
action 自身的下载只进入隔离目录，不作为发布源。create-only 上传完成后会执行发布后回读，
严格核对 release target、asset 名称、大小、digest、无额外文件，并确认原生 release 的
Latest 身份没有被扩展 release 污染。

只有四个 target 的归档、checksum、manifest 和聚合 provenance 全部匹配时，上传 job
才会继续。当前原生可执行文件没有平台代码签名；公开验证契约仅证明 SHA-256 checksum，
并在 provenance 中明确记录 signing `not_performed`，不会声称二进制已签名。
官方 `macos-26-intel` runner 可用期间，Intel macOS 仍是公开支持目标。ARM 发布目标
在 `macos-15` 上选择 Xcode 26.3，Intel 发布目标在 `macos-26-intel` 上选择
Xcode 26.6，并在 runner 架构或 macOS 26 SDK 不匹配时 fail closed；若任一托管镜像
或固定工具链退役，必须同时调整 runner 和发布契约。

Release Please 创建草稿并维护版本和变更日志。附件齐全后，工作流先通过预发布核对
公开下载的字节，再将稳定的原生版本设为 Latest。扩展发布保留原生 Latest。

CUA SDK revision 固定在 `Cargo.toml` 和 `Cargo.lock`。发布完整性检查不会操作用户桌面，
也不能证明真实用户环境中的 raw-input 行为。真实截图和输入仍要求当前操作系统具有原生
桌面权限、交互式会话和独立的运行时验收。
部分遮挡时，观察结果可能是无 redacted rectangles 的 exact-HWND WGC 内容，
也可能是带遮挡区域的 redacted desktop crop；坐标输入仍要求新鲜的无遮挡点证明。
