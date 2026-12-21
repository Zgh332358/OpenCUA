# OpenCUA (WinCUA)

> [!WARNING]
> **重要声明（实验性项目 / 存在大量 Bug）**
>
> - **本项目本身只是一种探索性的技术尝试，并非生产级成熟软件，目前存在较多 Bug 与不稳定表现。**
> - 再次强调：**这只是一次针对 Windows Computer-Use Agent 软件层架构的实验性尝试**，在复杂桌面环境、不同分辨率/DPI、动态网页（如小红书/微信等）、端侧 ONNX 推理以及多模型协议适配上**都可能频繁出现 Bug、识别偏差、点击偏移或流程异常**。
> - 请勿将其直接用于重要生产环境、敏感账号或不可逆操作；使用「接管 (Drive)」模式前请务必了解风险，并牢记**随时连按两次 `Esc` 可立即触发全局急停**。

**OpenCUA** 是一个实验性的 Windows 混合式 **Computer-Use Agent（桌面操作智能体）** 技术尝试与原型工作台，基于 **Rust + Tauri v2 + Fluent UI React v9 + ONNX Runtime** 构建。本项目仅用于探索与验证桌面智能体在软件层的可行路径，**仍在快速试错迭代中，存在很多 Bug，请谨慎评估后体验**。

它致力于在**不依赖昂贵云端像素盲猜**的前提下，通过软件层极致优化，将 **0-LLM 本地极速通道**、**无头工具层（Web / 受限 CLI）**、**端侧视觉感知（OmniParser v2 YOLO + PP-OCRv5 Mobile ONNX + 视频级脏块帧差缓存）** 与 **统一自主 ReAct 决策闭环** 深度融合，探索可执行、可验证、可控、可交付的 Windows 桌面自动化方案。

---

## 核心特性

- **统一自主 ReAct 闭环（Unified ReAct Loop）**
  - 废除僵硬的静态路由分支，Agent 在同一主循环内自由组合全部工具：OS 应用/网页启动、多跳 `web_search` / `web_fetch`、Path-A 受限 PowerShell 沙箱、按需 960p 坐标标尺截屏，以及实机键鼠宏批处理（`click → 160ms → type/paste → 80ms → enter`）。
  - 支持单帧图片滑窗（工具回合 0 视觉 Token）、停滞熔断守卫（Stagnation Guard）、推理模型 JSON 容错恢复与流式 SSE 传输。
- **双端侧 ONNX 视觉感知（零云端额外开销）**
  - 内置 Rust `ort 2.0`（支持 Windows DirectML GPU 加速与 CPU 自动回退）：
    - **OmniParser v2 (`icon_detect` YOLO ONNX)**：直接检出输入框、按钮、无文字图标（解决如小红书动态热词搜索框等纯 OCR 盲区）；
    - **官方 PP-OCRv5 Mobile ONNX**（4.6 MB Det + 15.8 MB Rec + 18,383 词表）：纯 Rust 实现 DBNet 行合并、双线性缩放与按宽排序动态分批 CTC 解码；无本地权重时平滑回退至 Windows 原生 WinRT OCR。
  - **视频级 `8×4` 脏块帧差增量缓存**：静态帧 `0 ms` 跳过推理，局部变化自动裁切 Dirty-ROI 增量重算并合并，结果与 UIA 控件树融合生成 `#id` Set-of-Mark（SoM）标框与 `100px` 坐标标尺网格。
- **3 级任务条件注意力减熵（Attention Entropy Compression）**
  - 按屏幕空间骨架（`@TOP_BAR` / `@LEFT_NAV` / `@MAIN_AREA` / `@RIGHT_PANEL` / `@BOTTOM_BAR`）自动分层：`Tier 1` 关键/交互元素无损保留、`Tier 2` 布局锚点压缩、`Tier 3` 静态噪声折叠；叠加时序变化 `[NEW]` 一票否决机制，大幅压缩上下文 Token。
- **安全护栏与隐私生命周期**
  - **硬件级 `Esc×2` 全局急停**（独立线程 `WH_KEYBOARD_LL` / `WH_MOUSE_LL` 钩子）+ **人工碰键鼠即刻中止打字** + **UIPI 管理员窗口隔离检测**。
  - **高危审批门（Approval Gate）**：对发送、删除、支付、高危快捷键及非只读 CLI 命令强制弹窗确认；内置 SSRF 内网抓取拦截与 CLI 硬黑名单。
  - **零残留采屏隐私保护**：Windows Graphics Capture（WGC）会话在 3 秒空闲、单次采屏结束、任务完成及关闭窗口时立即释放，彻底消除常驻黄色采屏边框；Win32 单实例互斥锁防止多开残留。
- **Fluent UI React v9 原生 Win11 桌面工作台**
  - 内置多模型兼容配置（OpenAI / Gemini / DeepSeek / OpenRouter / Ollama / 自定义兼容接口）、`实时画面` / `交付文档` 双视图切换、步骤级 6-Clock 耗时与减熵率展示、运行中暂停/插话纠偏（Steer）。
  - 每次任务交付自动归档离线 **HTML + Markdown** 报告至 `%APPDATA%\WinCUA\reports\`，并在界面末尾提供可一键在浏览器打开的文档链接。

---

## 系统架构

```mermaid
flowchart TD
    User["用户自然语言指令"] --> Fast{"Layer 0: 0-LLM 极速通道\n(严格纯单动作 < 30ms)"}
    Fast -->|"命中（如 打开微信 / 打开URL）"| DoneFast["直接执行结束 (0 Token)"]
    Fast -->|"复合任务 / 多跳调研 / 站内实操"| Loop["统一自主 ReAct 循环 (WinCUA v3)"]

    subgraph Brain["统一决策大脑 (agent.rs + main.rs)"]
        Ctx["上下文组装\n目标 + 历史证据 + 单帧图片滑窗"] --> LLM["流式 SSE LLM 决策\n+ 4层容错 JSON/Markdown 恢复"]
        LLM --> Guard{"停滞熔断 / 高危审批门\nEsc×2 硬件急停"}
    end

    Loop --> Ctx
    Guard -->|"高危操作"| Gate["人工审批弹窗 (Approval Gate)"]
    Gate -->|"批准"| Dispatch
    Guard -->|"低危放行"| Dispatch{"统一工具箱分发"}

    subgraph Tools["全能力工具箱 (win-cua-core)"]
        L1["L1 无头极速工具 (零截图)\nopen_app / open_url\nweb_search / web_fetch (SSRF防护)\nrun_cli (Path-A受限沙箱)"]
        L2["L2 实机键鼠宏批处理 (Drive)\nclick -> 160ms -> type/paste -> 80ms -> enter\nscroll / press / element_press"]
        L3["L3 端侧视觉感知 (960p)\nWGC + UIA + OmniParser v2 YOLO\nPP-OCRv5 Mobile + 8×4 脏块缓存\n100px 坐标标尺 + 3级注意力减熵"]
    end

    Dispatch --> L1
    Dispatch --> L2
    Dispatch --> L3

    L1 -->|"返回文本证据 (不发图)"| Check{"目标是否达成?"}
    L2 -->|"操作后等待变化并观察新画面"| L3
    L3 -->|"返回坐标图 + 融合控件树"| Check

    Check -->|"未完成 / 缺口追搜 / 点偏纠偏"| Ctx
    Check -->|"done=true"| Deliver["自动归档 HTML + Markdown 报告\n释放 WGC 黄框 + 展示交付文档与链接"]
```

---

## 项目结构

```text
OpenCUA/
├── Cargo.toml                     # Rust Workspace 配置（Release 优化）
├── crates/
│   ├── core/                      # win-cua-core：核心 Windows 感知、视觉与执行引擎
│   │   └── src/
│   │       ├── capture.rs         # WGC + D3D11 Staging 缓存 + 零拷贝缩放 + WIC JPEG + 静态缓存
│   │       ├── ax.rs              # IUIAutomation 单次 CacheRequest 控件树（跳过密码框与离屏节点）
│   │       ├── vision_onnx.rs     # OmniParser v2 YOLO + PP-OCRv5 Mobile ONNX + 8×4 脏块缓存 + 融合
│   │       ├── ocr.rs             # Windows 原生 WinRT OCR（无 ONNX 权重时自动兜底）
│   │       ├── som.rs             # 零依赖 BGRA Set-of-Mark (#id) 与 100px 坐标标尺网格渲染
│   │       ├── attention.rs       # 3 级任务条件注意力减熵压缩器与 [NEW] 时序增量检测
│   │       ├── input.rs           # Drive (SendInput + 剪贴板安全粘贴) 与 Background (PostMessageW)
│   │       ├── monitor.rs         # 独立线程 WH_KEYBOARD_LL / WH_MOUSE_LL Esc×2 急停与人工接管检测
│   │       ├── tools.rs           # 原生 OS 启动/聚焦/打开链接与 Explorer 定位
│   │       ├── instant.rs         # 0-LLM 严格单动作极速路由（含复合指令守卫）
│   │       ├── web_tools.rs       # L1 web_search (中英市场自适应) 与 SSRF 防护 web_fetch
│   │       ├── cli_sandbox.rs     # Path-A 受限 PowerShell 沙箱（硬黑名单 + 只读分类 + 15s 超时）
│   │       └── probe.rs           # 窗口枚举、DWM 边界、UIPI 提权检测与单实例互斥锁
│   └── server/                    # win-cua-server：本地 HTTP API 与调试控制台 (127.0.0.1:18765)
├── ui-tauri/
│   ├── src-tauri/                 # win-cua-desktop：Tauri v2 后端、ReAct 编排、报告归档与托盘
│   └── frontend/                  # React 19 + Vite 6 + Fluent UI React v9 桌面前端
├── scripts/
│   └── monitor_bench.py           # 6-Clock 感知压测、工具调用实验与历史日志排查脚本
└── docs/
    ├── ARCHITECTURE_PITFALLS.md          # 架构演进与工程踩坑全记录（强烈推荐阅读）
    └── MINISKYDIVE_ENGINEERING_NOTES.md  # 竞品调研：MiniSkydive 10 大工程思路与 OpenCUA 融合评估
```

---

## 实测性能基准（Windows 11 / Release）

| 模块 / 场景 | 实测耗时 / 指标 | 说明 |
| :--- | :--- | :--- |
| **0-LLM 极速通道**（打开微信 / Chrome 搜索） | **< 1 ms ~ 28 ms** | 进程聚焦 <1ms，URL 直达 ~27ms |
| **960p + 100px 坐标标尺采屏（热帧）** | **36 ms**（JPEG **52.4 KB**） | `scale+grid = 0 ms`，`jpeg = 1 ms` |
| **端侧 OmniParser v2 YOLO + PP-OCRv5 Mobile（冷帧）** | **723 ms**（YOLO 135ms + OCR 506ms） | CPU 实测检出 62 控件框 + 31 行文本 |
| **端侧视觉热帧（`8×4` 静态缓存命中）** | **20 ms**（`icon=0ms, ocr=0ms`） | 视频级脏块哈希 `CPU(cache)` |
| **端侧视觉热帧（局部变化 Dirty-ROI）** | **316 ms**（`ocr=149ms`） | 仅重算变化区域并增量合并 |
| **L1 `web_search` / `web_fetch`** | **350 ~ 1,200 ms** | 纯文本零截图，支持 SSRF 拦截 |
| **Path-A 受限 CLI 只读命令** | **~220 ms** | 隐藏窗口执行，16KB 截断 + 15s 超时 |

---

## 快速开始

### 1. 环境准备（Windows 10 / 11）

- **Rust 工具链**（1.92+ / MSVC）：`rustup`
- **Visual Studio 2022 C++ Build Tools**（含 MSVC 链接器与 Windows SDK）
- **Node.js**（20+）与 `npm`

### 2. 编译前端与 Rust Release 二进制

```powershell
# 1. 安装依赖并构建 Fluent UI 前端
cd ui-tauri\frontend
npm install
npm run build

# 2. 运行全部单元测试并编译 Release 版本（自动下载 ONNX Runtime 二进制）
cd ..\..
cargo test --workspace
cargo build --workspace --release
```

### 3. 启动桌面工作台

```powershell
.\target\release\win-cua-desktop.exe
```

首次启动后：
1. 进入左侧 **「设置 → 模型与连接」**，选择预设服务商（OpenAI / Gemini / DeepSeek / Ollama / 自定义兼容接口）并填入模型名与 API Key，点击 **「测试连接」**。
2. 进入 **「设置 → 感知与应用备注」**，点击 **「一键下载完整端侧模型」**（自动从 HuggingFace 镜像拉取 OmniParser v2 `icon_detect` 与官方 PP-OCRv5 Mobile 权重至 `%APPDATA%\WinCUA\models\`，支持 DirectML / CPU 自动加载）。
3. 返回 **「工作台」**，确认顶部为 **「接管 (Drive)」** 模式，输入自然语言任务即可开始执行。

> **安全提示**：执行期间随时连续按下两次 **`Esc`** 立即触发硬件级急停；人工触碰键盘或鼠标会自动中止当前打字。

---

## 本地监控与基准压测

```powershell
python scripts/monitor_bench.py --once
```

支持 `--live-tools`（实机执行常规工具测试）与 `--watch <秒>`（周期巡检并记录 `bench_logs/monitor.jsonl`）。

---

## 版本更新记录（Beta）

完整迭代记录见 **[CHANGELOG.md](CHANGELOG.md)**，配套 Step Code 插件仓库见 **[Zgh332358/stepcode-CUA](https://github.com/Zgh332358/stepcode-CUA)**。

| 版本 | 发布日期 | 核心更新 |
| :--- | :--- | :--- |
| **`v0.6.2-beta`** *(当前)* | 2026-12-21 | MCP 全量 JSON-RPC 抓包黑匣子（`mcp_trace.jsonl` + 控制台「抓包」页）、`auto_window_capture` 自动单窗口 1:1 高清聚焦（根治 2K 糊字与右侧控制台镜中镜套娃）、全屏默认升级至 `1280px / 0.82`、`cua_act` 单次 >5 步硬上限守卫；配套 `stepcode-CUA v0.3.2-beta` |
| `v0.6.1-beta` | 2026-12-21 | 根治微信 4.0（`Weixin.exe`）前台窗口锁与多辅助窗/托盘隐藏聚焦失败（`AttachThreadInput` + TopMost 脉冲 + `GetForegroundWindow()` 真核验 + `focus_window` 原子动作）、无锁原子 `/api/status` 消除 700ms 轮询阻塞、Google Material Design 3 控制台重构；`30/30` 单测通过 |
| `v0.6.0-beta` | 2026-12-21 | 双端防失忆与任务完成度锚点：共享 `TaskNotebook`、`plan/check/note` 持久笔记、8 步前单行轨迹压缩、尾部近因格式锚点、100 步智能调控 `StepGovernor` 与插件 `cua_notebook` 进度看板；`29/29` 单测通过 |
| `v0.5.0-beta` | 2026-12-21 | 吸收 MiniSkydive P0 三件套：`cua_act` 原子化返图、`som::draw_click_marker` 红白十字准星、`[0..1]` 小数坐标、`cmd+ → ctrl+` 防误锁屏映射、统一覆盖层缓存修复；配套 `stepcode-CUA v0.2.0-beta` |
| `v0.4.0-beta` | 2026-12-18 | 嫁接 Freefall 流式 DSL / `stale_target` / 仿真测试套件、修复 XML `<tool_call>` 提前终止交付、推出 Step Code 插件端与右侧 `CUA 设置` 控制台（自动释放黄框） |
| `v0.3.0-beta` | 2026-12-17 | 接入端侧 ONNX 视觉管线（OmniParser v2 + PP-OCRv5 Mobile + `8×4` 脏块缓存） |
| `v0.2.0-beta` | 2026-12-17 | Unified ReAct + 100px 坐标网格 + Direct Drive 键鼠加固 + 离线 HTML/MD 报告交付 |
| `v0.1.0-beta` | 2026-12-16 | Rust (`win-cua-core`) + Tauri v2 + Fluent UI v9 桌面工作台与 `Esc × 2` 急停首发 |

---

## 架构演进与工程踩坑全记录

在从极简 Windows 采屏原型演进到 **Unified ReAct + 端侧 OmniParser v2 + PP-OCRv5 Mobile + Step Code 双形态插件** 的过程中，我们在 **WGC 隐私边框、Tauri UIA 死锁、Chromium 打字失效、死路由阉割 Agent 自主性、小红书热词搜索框 OCR 盲区、推理模型 JSON 断头 / XML & DSML 工具标签误判完成、微信 4.0 前台窗口锁、2K 糊图与控制台镜中镜套娃、长程失忆与步数治理、MCP 全量抓包** 等路径设计上踩过 **27 个真实工程深坑**，并沉淀出 **5 条核心工程铁律**。

完整复盘、根因分析与最终落地方案已整理成独立技术文档，强烈建议结合代码阅读：

- 👉 **[架构演进与工程踩坑全记录：docs/ARCHITECTURE_PITFALLS.md](docs/ARCHITECTURE_PITFALLS.md)**
- 👉 **[竞品调研：MiniSkydive 10 大工程思路与 OpenCUA 融合评估](docs/MINISKYDIVE_ENGINEERING_NOTES.md)**

---

## License

MIT
