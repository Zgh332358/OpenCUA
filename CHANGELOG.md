# 更新日志（Changelog）

> **说明**：OpenCUA (WinCUA) 当前处于**实验性测试阶段（Beta）**，所有版本均在 Windows 11 实机环境中完成构建与验证。

---

## `v0.6.2-beta` (2026-12-21) — MCP 全量原始抓包黑匣子 + 单窗口 1:1 高清采屏 + 5 步批次防线

- **MCP 全量 JSON-RPC 原始抓包（`crates/server/src/trace.rs`）**：
  - 自动无截断记录每次 `tools/call` 的完整入参与返回文本至 `%APPDATA%\WinCUA\mcp_trace.jsonl`（8MB 自动轮转，base64 图像折叠为体积占位）；
  - Google MD3 右侧控制台新增 **`抓包`** 标签页，支持逐条展开 `REQUEST ARGS / RESPONSE`、一键刷新、一键复制全量 JSON 与清空。
- **自动单窗口高清采屏与 2K 屏默认清晰度升级**：
  - 新增 `auto_window_capture`（默认开启）：聚焦微信等桌面软件后，`cua_act` / `cua_observe` 自动锁定仅截取目标窗口本身（如微信 `1193×1187` 1:1 原生清晰度），彻底消除 2K 屏缩成 960p 全屏文字糊成马赛克以及右侧 Step Code 控制台“镜中镜无限套娃”的视觉干扰；
  - 默认采屏宽度提升至 `1280px`、JPEG 质量提升至 `0.82`。
- **防盲目长宏批次守卫**：`cua_act` 硬性限制单次最多 5 个动作，杜绝模型一次盲塞 9 步宏导致误点错聊天窗口。

---

## `v0.6.1-beta` (2026-12-21) — Win32 强置顶激活 + 微信 4.0 多窗/托盘唤醒 + 防盲扫规则

- **Win32 强置顶与真前台核验（`probe.rs` + `tools.rs`）**：
  - `ensure_window_in_front()` 升级为 `AttachThreadInput` + `SW_RESTORE` + `HWND_TOPMOST/NOTOPMOST` Z-order 脉冲 + `BringWindowToTop` + 带 `EVENT_TAG` 的 Alt 解锁回退，**强制校验 `GetForegroundWindow()` 真正切换成功**，彻底根治无头后台进程调 `SetForegroundWindow` 被系统静默拦截却谎报 `OK` 的问题。
  - 新增 `find_target_including_minimized()` 与最大面积选窗评分（避开微信 4.0 小型辅助窗/最小化漏检）；`app_aliases` 自动剥离 `.exe` 后缀并在托盘隐藏时自动走快捷方式单实例唤醒。
- **原子 `focus_window` 与防连续盲扫规则**：
  - MCP `cua_act` 新增 `focus_window` 动作；`act_batch` 在窗口切换后自动等待 `240ms` 焦点稳定；
  - 桌面版提示词与插件版 `SKILL.md` 新增微信 `Ctrl+F` + `paste` 搜人规范与「连续 `inspect_region` 不超 2 次」防盲扫规则。
- 全仓单元测试增至 **30 / 30 全部通过**，并实机验证 `Weixin.exe` 强置顶 `[verified foreground]` 通过。

---

## `v0.6.0-beta` (2026-12-21) — 双端防失忆与任务完成度锚点 (`TaskNotebook`) + Recency 格式锚点

### 核心共享层（`crates/core/src/notebook.rs`）
- 新增零 OS 依赖的共享工作记忆模块 `TaskNotebook`：统一管理 `checklist`（任务完成度锚点）、`notes`（永不驱逐的无损关键事实草稿本）与 `step_summaries`（早期步骤单行轨迹摘要）。
- 扩展流式 DSL（`command_dsl.rs`）新增 `plan`、`check`、`note` 三条认知记忆指令（直接挂在 `ParsedLine`，与底层 OS 执行器 `WinCuaEngine` 完全零耦合）。

### 桌面软件版（`win-cua-desktop`）
- **彻底解决超过 8 步失忆**：`TaskNotebook` 的任务清单与 `note` 笔记永久置顶在 Prompt 顶部不参与 `take(8)` 滑窗截断；第 `1..(N-8)` 步自动压成每步 1 行的轨迹摘要保留在上下文中，避免重复点击或编造早期内容。
- **防格式漂移近因锚点**：在 `user` 消息尾部固定注入 2 行 `[FORMAT ANCHOR]`，显著降低长步数下滑回 XML/DSML 标签的概率。
- 步数耗尽兜底报告自动附带已记录的所有 `note` 笔记，防止关键信息丢失。

### Step Code 插件版与右侧控制台（`win-cua-server` · `stepcode-CUA v0.3.0-beta`）
- 新增第 8 个 MCP 工具 **`cua_notebook`**（支持 `reset` / `set_plan` / `check` / `add_note` / `get`，自动持久化至 `%APPDATA%\WinCUA\plugin_notebook.json`），防止长任务触发 Step Code 上下文 Compaction 后洗丢关键事实。
- 右侧 Web 控制台新增 **「进度与笔记」** 实时看板（进度条 + 清单勾选状态 + 无损笔记列表 + 一键复制/清空）。
- **进程无锁高并发优化与 Google Material Design 3 控制台重构（`win-cua-server`）**：
  - `/api/state` 彻底移除阻塞引擎线程的 3 次同步 channel 往返，改为无锁原子读取急停/采屏态 + 启动缓存端侧视觉态 + `notebook_rev` 增量跳过，MCP 执行重负载 OCR/点击期间控制台丝滑不卡顿；新增 `pid` / `uptime_s` / `total_mcp_calls` 实时遥测，以及 `/api/reload_vision`、`/api/events/clear`、`/api/notebook/toggle`、`/api/notebook/note` 交互接口。
  - 右侧 Web 控制台完全重构为 **Google Material Design 3 / Google AI Studio 风格**：MD3 表面层级、矢量图标、分段胶囊按钮、MD3 拨动开关与底部 Snackbar 自动保存、元素检查器**悬停实时高亮画面边界框**（类似 Chrome DevTools）、画布点击涟漪反馈、可勾选清单与手动补记笔记。
- 全仓单元测试增至 **29 / 29 全部通过**。

---

## `v0.5.1-beta` (2026-12-21) — 100 步智能步数调控器 (`StepGovernor`) 与 DSML 剥壳修复

- **智能步数调控器（`crates/core/src/step_governor.rs`）**：
  - 将单次任务步数上限从 `30` 提升至 **`100`**，设置面板支持 `1–100` 步调节与一键「拉满 100」。
  - 新增「智能步数调控」：任务仍在有效推进时按 `+15` 步自动续步至硬上限 `100`；引入**双重防死循环熔断**（连续 4 步桌面画面无变化 或 连续 4 步重复相同动作自动止损）；临近硬上限最后 3 步向模型注入收尾倒计时提醒，促使完整交付报告。
- **DSML 工具标签实时剥壳与误交付拦截**：修复模型输出 `<｜｜DSML｜｜ invoke name="inspect ...">` 时被误判为 `done` 交付正文的问题。
- 全仓单元测试增至 **27 / 27 全部通过**。

---

## `v0.5.0-beta` (2026-12-21) — MiniSkydive P0 工程三件套 + Step Code 插件 v0.2.0-beta

### 核心引擎（`win-cua-core`）
- **点击红白十字准星闭环纠偏**：新增 `som::draw_click_marker()`（零依赖 BGRA 绘制，`<0.1ms`）；`WinCuaEngine` 记录最近一次点击落点并在下一帧自动绘制白边红圈十字准星（消费一次后清空，切窗口/滚动/打开 URL 自动清除）。
- **统一覆盖层与 JPEG 缓存路径**：合并 `observe()` 中 3 处重复覆盖层与编码逻辑，修复新帧偶发漏画 100px 坐标网格的缺陷，并将 `click_marker` 纳入 `JpegCacheKey`。
- **小数比例坐标自动兼容**：`normalize_frame_coord()` 自动将 `[0.0, 1.0]` 内的真小数坐标缩放到帧像素尺寸，整数坐标保持原样。
- **跨平台快捷键安全映射与防卡键**：`normalize_chord_vks()` 自动将组合键中的 macOS `cmd+l / cmd+c / cmd+shift+t` 映射为 Windows `ctrl+...`（防止模型误触发 `Win+L` 锁屏），并确保 `drive_press` 异常路径强制释放修饰键 `KEYUP`。
- **流式 DSL 清洗加固**：自动剥离 Markdown 列表/编号前缀（`1. ` / `- ` / `` ` ``）并规范中英文弯引号。
- **测试扩展**：全仓单元测试提升至 **23 / 23 全部通过**。

### Step Code 插件与右侧控制台（`win-cua-server` · `stepcode-CUA v0.2.0-beta`）
- **原子化 `cua_act`（执行 + 等待稳定 + 自动返新图）**：新增 `EngineCmd::ActAndObserve` 与 `return_screenshot` / `settle_ms` 参数，一次 MCP 往返同步完成执行、等待画面变化、返回新截图（带 100px 网格与红白准星）并自动释放黄框，多步任务轮次直接减半。
- **单一配置转换**：新增 `CuaSettings::to_observe_options()` 与 `ObserveHttpResponse::from_result()`，消除 MCP 与 HTTP 通道参数重复拼装。
- **右侧控制台 `CUA 设置` 扩展**：新增「点击后绘制红白十字准星」与「`cua_act` 执行后自动返回新截图」两项持久化开关。

### 文档
- 新增竞品工程调研文档 [docs/MINISKYDIVE_ENGINEERING_NOTES.md](docs/MINISKYDIVE_ENGINEERING_NOTES.md)。

---

## `v0.4.0-beta` (2026-12-18) — Freefall 三大架构嫁接 + Step Code 插件首发

- **Freefall 架构精华嫁接**：引入逐行流式命令 DSL 与 `StreamGuard`、执行前 `stale_target` COM 复核、点击关键词安全底线 + 零宽字符清洗、`TARGET_NOT_IN_FRONT` 前台防劫持校验与离线仿真回归套件 `sim_harness.rs`。
- **XML `<tool_call>` 容错恢复**：修复 `step-5` 滑回原生 XML `<tool_call_*>` 时被兜底解析误判为 `done=true` 提前结束交付的问题。
- **独立 Step Code 插件端首发（`stepcode-CUA v0.1.0-beta` → `v0.1.1-beta`）**：`win-cua-server --mcp` 单进程双通道提供 7 个 MCP 工具 + 可嵌入 Step Code 右侧 `浏览器 (Ctrl+T)` 面板的实时 Web 控制台、持久化 `CUA 设置` 与默认采屏后自动释放桌面黄色边框。

---

## `v0.3.0-beta` (2026-12-17) — 端侧 ONNX 视觉管线（OmniParser v2 + PP-OCRv5 Mobile）

- 集成 `ort 2.0.0-rc.15`（DirectML / CPU 自动回退）、OmniParser v2 `icon_detect.onnx`、官方 PP-OCRv5 Mobile ONNX（BGR 通道顺序、DBNet 横向行合并、双线性缩放、按宽排序批推理）与 `8×4` 视频级脏块缓存（冷帧 723ms / 静态热帧 20ms / 局部脏块 316ms）。
- 设置面板新增端侧模型状态卡片与一键拉取功能。

---

## `v0.2.0-beta` (2026-12-17) — Unified ReAct、Direct Drive 加固与离线报告交付

- 移除僵化三分支路由，升级为统一自主 ReAct 循环 + 100px 坐标标尺网格 + L1 `web_search` / `web_fetch` + Path-A 受限 PowerShell 沙箱。
- 默认切换至 `Drive` 模式，加固 `SendInput` 组合键时序、剪贴板安全粘贴中文（180ms 恢复保护）与点击到输入的 160ms 焦点稳定等待。
- 修复 Fluent UI `<Card>` 布局压扁，新增 `DeliverableViewer` 与离线 `.html` / `.md` 报告自动归档及原生 `ShellExecuteW` 一键打开。

---

## `v0.1.0-beta` (2026-12-16) — WinCUA Rust + Tauri v2 骨架首发

- 实现 WGC + D3D11 Staging 零拷贝采屏、单次 `CacheRequest` IUIAutomation 无障碍树、WinRT OCR 兜底、`Esc × 2` 全局低级键盘/鼠标急停钩子、Tauri v2 + Fluent UI React v9 桌面工作台。
