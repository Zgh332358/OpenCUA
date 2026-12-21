# 竞品与参考架构调研：`MiG-NJU/MiniSkydive` 工程思路拆解与 OpenCUA 融合评估

> **参考仓库**：[`MiG-NJU/MiniSkydive`](https://github.com/MiG-NJU/MiniSkydive)（南京大学 MiG 团队，OpenAI Skydive 风格的开源跨端实时桌面 Agent）
> **调研日期**：2026-12-21
> **配套文档**：[架构演进与工程踩坑全记录](./ARCHITECTURE_PITFALLS.md)

---

## 一、仓库整体结构（统一大脑 + 多端薄壳）

```text
MiniSkydive/
├── src/skydive_agent/            # 统一 Python 大脑内核
│   ├── agent/                    # runtime.py（快慢双核流式运行时）/ reflector.py / prompts.py
│   ├── context/                  # memory.py（32K KV-Cache 记忆）/ history_store.py（双格式持久归档）
│   ├── actions/                  # parser.py（逐行 DSL）/ executor.py / windows_executor.py / android_executor.py / bash_tool.py / esc_monitor.py
│   ├── audio/                    # 流式 VAD + 本地 SenseVoice-Small int8 ASR
│   ├── api/                      # HTTP/WS 服务 + console_ui.py + skydive_session.py
│   ├── llm/                      # DualModeLLM（同一模型切换 Fast / Slow 推理）
│   └── mcp_server.py             # 零依赖 MCP stdio 服务
├── app/                          # macOS 原生 Swift 外壳（ScreenCaptureKit + Metal 透明画笔 + 字幕）
├── windows/                      # Windows Go 启动器/安装包 + Python Win32 执行器
├── android/                      # Android Kotlin 原生 App（无障碍服务 + 悬浮球 + 墨迹画布）
├── plugin/skydive-computer-use/  # 通用 MCP + SKILL.md 插件包
├── scripts/
│   └── image_dedup_proxy.py      # 多轮历史截图 SHA-256 去重代理
└── tests/                        # 19 个专项回归测试（KV-Cache、流式派发、Windows 仿真、打断等）
```

---

## 二、10 个特定工程痛点与 MiniSkydive 的解决思路

### 1. 响应延迟高（等说完 + 等想完 + 等整段输出完才动手）
- **模块**：`agent/runtime.py`、`actions/parser.py`
- **解法**：**三段流水线抢跑**
  - **Partial ASR 抢跑**：语音流未说完时，若识别前缀已命中安全动词白名单（`_EARLY_PARTIAL_SAFE_VERBS`：`open_app` / `open_url` / `move` / 屏幕标注等）即提前执行；高危动词严格禁止抢跑。
  - **Fast 模式无 CoT + 逐行流式派发**：`LineActionParser` 收到一行完整命令立即执行，不等整段生成完毕。
  - **快执行 / 慢思考解耦**：Fast 模式专注低延迟出动作；动作执行完毕后再由 Slow 模式（Low-Think JSON）判定 `task_completed` / `should_continue` / `next_action_plan`。

### 2. 多轮带图上下文溢出与 KV-Cache 失效
- **模块**：`context/memory.py`（`SharedKVCacheMemory32K`）
- **解法**：**三层严格 Append-Only 记忆 + 滞回块压缩（90% → 65%）**
  - Fast 与 Slow 共用同一份不可变 `Message 0` System Prompt；开局 `Pinned Prefix`（默认 ~4096 tokens，含初始截图与核心目标）永久锁定不驱逐。
  - 占用 ≤ 90% 时只追加不改历史，保证接近 100% KV-Cache 前缀命中。
  - 超过 90% 时一次性将中间最旧的未锁定轮次压为 1 条带时间戳和帧号 `[img seq=A..B]` 的摘要，压回 65%，避免每轮滑窗重算 Prefill。

### 3. 多轮重传历史大图的网络带宽爆炸
- **模块**：`scripts/image_dedup_proxy.py`
- **解法**：**本地透明图像去重代理（SHA-256 指针还原）**
  - 新图携带 `cache_key: <sha256>`，后续轮次历史图替换为 `cache://<sha256>`。
  - 本地代理转发给推理服务前 `<0.2ms` 还原为**字节级完全一致**的原始 base64，既省 95%+ 带宽又保住 100% 服务端 KV-Cache / 多模态缓存；缓存缺失返回 `HTTP 409 + missing_keys` 透明补传。

### 4. 点偏了却不自知（缺乏视觉闭环纠错）
- **模块**：`agent/runtime.py`
- **解法**：**动作后新帧直接绘制“白边红圈 + 红色十字准星”**
  - 每次点击执行完截新图时，直接在图片上把上一拍实际落点画成醒目的红白十字准星（半径 14px）发回给模型，模型一眼就能发现点偏并立刻修正。

### 5. 长任务压缩后遗忘与跨软件信息回溯
- **模块**：`context/history_store.py`、`agent/reflector.py`
- **解法**：**双格式全量落盘 + 按需均匀抽帧召回（Computer Memory）**
  - 所有事件与截图按毫秒时间戳落盘为 `history.txt`、`events.jsonl` 与 `frames/seq_*.jpg`。
  - Slow 模型可通过 `recall_history HH:MM:SS HH:MM:SS` / `last 5m` / `turns A-B` / `seq A-B` 按需召回该区间日志及均匀采样的历史关键帧。

### 6. 大模型输出格式飘移
- **模块**：`actions/parser.py`
- **解法**：**高容错前处理管道**
  - 清洗 `<|DSML|invoke ...>` 标签、Markdown 列表前缀、中英文弯引号；
  - 坐标自动兼容 `0..1000` 归一化整数与 `0.0..1.0` 小数；
  - 剥离行尾 `# 注释` 时精准保护引号内文本与 `#RRGGBB` 十六进制色值。

### 7. Agent 自己按 `Esc` 误触发全局急停钩子
- **模块**：`actions/windows_executor.py`、`actions/esc_monitor.py`
- **解法**：**合成输入打标（Synthetic Input Tagging）**
  - `SendInput` 注入时在 `dwExtraInfo` 写入魔数 `SYNTHETIC_WIN_TAG = 0x534B5944`（`"SKYD"`），键盘钩子识别到该标记即放行，只响应真人物理按键。

### 8. Windows 高 DPI / 多屏漂移、中文输入法乱码与快捷键差异
- **模块**：`actions/windows_executor.py`
- **解法**：**纯 Win32 底层归一化**
  - `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)`；
  - 鼠标坐标通过 `SM_XVIRTUALSCREEN / SM_CXVIRTUALSCREEN` 映射至 `MOUSEEVENTF_VIRTUALDESK`（`0..65535`）原生支持副屏负坐标；
  - 中文/Emoji 直接走 UTF-16LE `KEYEVENTF_UNICODE`；
  - 自动将 `cmd+c` / `opt+...` 翻译为 Windows 快捷键，异常路径保证修饰键 `KEYUP` 释放。

### 9. MCP 插件每步都要调两次工具（`act` → `screenshot`）导致往返翻倍
- **模块**：`mcp_server.py`
- **解法**：**原子化 `Act + Settle + Observe`**
  - `computer_action` 默认带 `return_screenshot=True, settle_ms=220`，一次 MCP 调用完成“执行动作 → 等待界面稳定 → 返回新截图与分辨率”，直接省掉一半的 MCP 轮次和 LLM 思考延迟。

### 10. 执行过程像黑盒、缺乏协作反馈
- **模块**：`app/Sources/MiniSkydiveKit/Overlay/`、`android/.../InkOverlayView.kt`
- **解法**：**原生穿透点击透明画布 + 底部字幕**
  - Agent 通过 `pen` / `marker` / `label` / `caption` 在屏幕上实时画圈、指路、出字幕，并支持随时 `Esc` 或语音打断。

---

## 三、以 OpenCUA / stepcode-CUA 为核心架构的融合评估

我们当前的核心架构是 **Rust (`win-cua-core`) + Tauri v2 (`win-cua-desktop`) + 单进程双通道 MCP/Web 控制台 (`win-cua-server --mcp`) + 端侧 ONNX (`OmniParser v2 + PP-OCRv5 Mobile`)**。与 MiniSkydive 的纯 VLM + Python 运行时相比，我们在 **原生 Windows 底层性能（WGC + UIA + 端侧 ONNX + 零依赖 Rust）** 上优势明显，但在 **多轮 MCP 往返效率、视觉纠错闭环、长程 KV-Cache 记忆与终审防早停** 上可以精准吸收其精华：

| 编号 | 借鉴项 | 我们现状 | 融合结论 | 在 OpenCUA / stepcode-CUA 中的具体落点 |
| :--- | :--- | :--- | :--- | :--- |
| **#9** | **`cua_act` 合并“执行 + 智能等待 + 返回新截图”** | 目前 `cua_act` 只返回文本结果，Step Code 每步必须再调一次 `cua_observe` | **✅ P0 强烈建议立刻做** | `crates/server/src/mcp.rs`：给 `cua_act` 增加 `return_screenshot`（默认 `true`）与 `settle_ms`，结合我们已有的 `wait_for_screen_change` 事件驱动等待 + `auto_release_capture`，直接砍半 Step Code 多步任务耗时 |
| **#4** | **动作后新帧绘制“红白十字准星”回显** | 仅文本回报 `OK: clicked (x, y)`，点偏时模型难察觉 | **✅ P0 强烈建议立刻做** | `crates/core/src/som.rs`：纯 BGRA 内存绘制 15 行代码零依赖实现（`<1ms`），在点击后的下一帧标出上一拍落点，同时同步显示在 Step Code 右侧控制台画面上 |
| **#6** | **解析器兼容 `0..1` 小数坐标与跨平台快捷键 (`cmd+c` → `ctrl+c`)** | 已有流式 DSL + XML `<tool_call>` 恢复，但未自动换算小数坐标与 `cmd+` | **✅ P0 顺手补齐** | `crates/core/src/command_dsl.rs` & `crates/core/src/input.rs`：几十行代码即可补全，减少跨模型（Claude/GPT/Step）格式摩擦 |
| **#2** | **Append-Only KV-Cache 记忆 + 90%→65% 滞回压缩** | 桌面版长任务历史拼接较朴素，容易破坏前缀缓存 | **🟡 P1 中期优化（桌面版）** | `ui-tauri/src-tauri/src/main.rs` & `agent.rs`：固定不可变 System Prompt + 首帧 Pinned + 滞回压缩（Step Code 插件版由 Step Code 自身管理上下文，无需重复做） |
| **#5** | **`history.txt` + `frames/` 落盘与 `recall_history` 按需回溯** | 已有报告归档与 telemetry JSONL，但无按帧/时间段召回工具 | **🟡 P1 中期优化** | `crates/server/src/mcp.rs` 新增可选 `cua_recall_history` 工具，用于长任务跨页面/跨应用对比（如比价、多帖子汇总） |
| **#1** | **慢反思终审（仅在宣布 `done` 或停滞时触发）** | 桌面版单模型一步内同时决策动作和 `done` | **🟡 P2 按需引入** | 在桌面版 `done` 前增加一次轻量验收校验，防止未收集完整信息就提前交付；插件版由 `step-5` 自身思考完成 |
| **#7** | **`dwExtraInfo` 防自触发急停** | **✅ 我们已原生实现**（`monitor.rs` 的 `EVENT_TAG = 0x5749_4E43_5541_0001`） | **已具备，无需重做** | 保持现有 Rust 低级钩子实现即可 |
| **#8** | **Per-Monitor DPI v2 + 多屏 + 中文输入** | **✅ 我们已原生实现**（`lib.rs` DPI v2 + `input.rs` 剪贴板安全粘贴） | **已具备（可补 `VIRTUALDESK` 副屏检查）** | 仅需在多显示器负坐标场景下核对 `input.rs` 虚拟桌面归一化 |
| **#3** | **`image_dedup_proxy.py` 本地去重代理** | 我们主要对接云端商业 API（StepFun/OpenAI/Gemini），而非自建 vLLM 隧道 | **❌ 暂不建议引入** | 商业 API 不识别 `cache://<sha256>` 协议；仅当你未来自建远程 vLLM 视觉集群时再启用 |
| **#10** | **语音流式 VAD/ASR + 原生透明墨迹画布** | 我们定位偏工程/办公任务闭环与 Step Code 插件协同 | **❌ 暂不建议照搬** | 语音+画笔会显著增加桌面端复杂度与权限负担，偏离当前“快准稳完成任务并交付文档”的主线 |
