# OpenCUA (WinCUA) 路径设计与工程踩坑全记录

本文档完整记录了 OpenCUA 从 Windows Computer-Use 极简骨架（v1）演进到统一自主 ReAct Agent + 端侧视觉感知（v3 + Phase 2）过程中，在**系统底层、感知层、决策路由、模型协议、执行时序与前端交互**六个维度踩过的真实工程深坑、根因定位与最终落地方案。

---

## 目录

1. [路由与智能体架构篇](#一路由与智能体架构篇)
   - [坑 1：贪婪正则极速通道误劫持复合指令](#坑-1贪婪正则极速通道误劫持复合指令)
   - [坑 2：硬编码三分支路由把 Agent 阉割成了“死脚本”](#坑-2硬编码三分支路由把-agent-阉割成了死脚本)
   - [坑 3：真浏览器展示与后台 RSS 检索沦为“两条平行线”](#坑-3真浏览器展示与后台-rss-检索沦为两条平行线)
   - [坑 4：Bing RSS 中文市场偏置导致国际评测榜单搜不到](#坑-4bing-rss-中文市场偏置导致国际评测榜单搜不到)
2. [视觉感知与端侧模型篇](#二视觉感知与端侧模型篇)
   - [坑 5：纯文字 OCR 的死穴——小红书动态热词搜索框与 Chrome 稀疏 UIA](#坑-5纯文字-ocr-的死穴小红书动态热词搜索框与-chrome-稀疏-uia)
   - [坑 6：Text-First 策略在浏览器工具栏上的“假富文本”误判](#坑-6text-first-策略在浏览器工具栏上的假富文本误判)
   - [坑 7：PP-OCRv5 模型选错版本（84MB 服务端 vs 4.6MB 移动端）与预处理 4 连坑](#坑-7pp-ocrv5-模型选错版本84mb-服务端-vs-46mb-移动端与预处理-4-连坑)
   - [坑 8：软件层感知从 250ms 压到 29~41ms 的 6-Clock 拆解优化](#坑-8软件层感知从-250ms-压到-2941ms-的-6-clock-拆解优化)
3. [大模型协议与推理稳定性篇](#三大模型协议与推理稳定性篇)
   - [坑 9：长思考模型 60 秒非流式网关强制断连](#坑-9长思考模型-60-秒非流式网关强制断连)
   - [坑 10：推理模型流式输出偶发“吞掉 JSON 外层前缀”](#坑-10推理模型流式输出偶发吞掉-json-外层前缀)
   - [坑 11：`#[serde(default)]` 空壳静默解析吞掉最终报告，交付变成“任务已完成”](#坑-11serdedefault-空壳静默解析吞掉最终报告交付变成任务已完成)
4. [Windows 底层执行与安全边界篇](#四windows-底层执行与安全边界篇)
   - [坑 12：为什么“不能直接打字”——`DryRun` / `Background (PostMessageW)` 在现代浏览器上全失效](#坑-12为什么不能直接打字dryrun--background-postmessagew-在现代浏览器上全失效)
   - [坑 13：点击输入框后立刻打字/粘贴丢字与 `Ctrl+V` 剪贴板过早恢复](#坑-13点击输入框后立刻打字粘贴丢字与-ctrlv-剪贴板过早恢复)
   - [坑 14：Tauri v2 主线程同步调用 UIA 触发自身窗口 `WM_GETOBJECT` 死锁（未响应）](#坑-14tauri-v2-主线程同步调用-uia-触发自身窗口-wm_getobject-死锁未响应)
   - [坑 15：Windows Graphics Capture 常驻黄色采屏边框与多实例残留](#坑-15windows-graphics-capture-常驻黄色采屏边框与多实例残留)
   - [坑 16：Path-A 受限 CLI 沙箱黑名单误伤正常参数与中文 UTF-8 截断 Panic](#坑-16path-a-受限-cli-沙箱黑名单误伤正常参数与中文-utf-8-截断-panic)
5. [桌面前端与交付体验篇](#五桌面前端与交付体验篇)
   - [坑 17：Fluent UI v9 `<Card>` 在纵向 Flex 滚动容器中被压扁裁切](#坑-17fluent-ui-v9-card-在纵向-flex-滚动容器中被压扁裁切)
   - [坑 18：长交付文档挤在窄侧边栏里且缺少可外开链接](#坑-18长交付文档挤在窄侧边栏里且缺少可外开链接)

---

## 一、路由与智能体架构篇

### 坑 1：贪婪正则极速通道误劫持复合指令

- **现象**：用户输入 `"直接打开浏览器搜索minimax并且告诉我他们最近发了什么"`，0-LLM 快速通道直接匹配到 `"打开浏览器搜索..."`，把整句 `"minimax并且告诉我他们最近发了什么"` 当成搜索词丢给 Bing 并立刻宣告任务完成，既搜偏了也没给总结。
- **根因**：快速通道只看前缀关键词，没有区分「纯单动作指令」与「复合多步 / 信息提取汇总指令」。
- **解法**（`crates/core/src/instant.rs`）：
  - 引入严格的 `NON_INSTANT_MARKERS` 守卫表（拦截 `并且 / 然后 / 告诉 / 总结 / 汇总 / 分析 / 发了什么 / 最新 / 发消息 / 点击 / 输入` 等词）。
  - 0-LLM 通道严格收敛到纯粹的确定性单动作（如 `"打开微信"`、`"打开chrome搜索stepfun"`），其余一律交由 Agent 自主闭环处理。

---

### 坑 2：硬编码三分支路由把 Agent 阉割成了“死脚本”

- **现象**：在 v2 阶段我们设计了 Stage 1 意图拆解 → `if hybrid_web_and_browser { ... } else if cli_task { ... } else { gui_agent }`。结果：
  1. 问 `"搜索 StepFun 新模型并查 AA 榜单分数"` 时，系统在还不知道新模型叫 `Step 5` 时就一次性写死了 2 条静态 query，查完发现没分数就直接放弃总结，**不会拿查到的 `Step 5` 发起第二轮追搜**；
  2. 问 `"打开小红书探索页并在搜索框搜 stepfun"` 时，也被分进了 `hybrid_web_and_browser`，只开了网页就跑两次 Bing 检索草草结束，**从未真正进入键鼠操作**。
- **根因**：把“工作流编排（Workflow Script）”错当成了“自主智能体（Agent）”。一旦用 `if/else` 锁死执行路径，模型就失去了“观察结果 → 发现信息缺口 → 更换工具或实机操作 → 自我纠偏”的自主权。
- **解法**（v3 架构重构，`ui-tauri/src-tauri/src/main.rs` & `agent.rs`）：
  - 彻底废除 `hybrid_web_and_browser` / `cli_task` 硬编码死分支，统一为**单一自主 ReAct 主循环**。
  - 所有工具（`open_url` / `open_app` / `web_search` / `web_fetch` / `run_cli` / `observe_screen` / `inspect_region` / `click` / `type` / `paste` / `press` / `scroll`）在同一循环内由 Agent 自主按需组合。
  - 为控制速度与成本，合并掉了独立的 Stage 1 意图拆解与 Stage 3 独立总结两次 LLM 往返（立省 20~25s），同时工具回合零截图、视觉回合采用单帧滑窗，并加入 **Stagnation Guard（停滞熔断）** 防止死循环。

---

### 坑 3：真浏览器展示与后台 RSS 检索沦为“两条平行线”

- **现象**：用户肉眼在后台打开的 Chrome Bing 页面里清楚看到了 `AI Overview: Step 5 得分 40`，但 Agent 的交付报告却写着「未找到 AA 榜单分数」。
- **根因**：`open_url` 只是把页面在用户的 Chrome 中打开，后台 `web_search` 实际请求的是静态 Bing RSS XML，不包含浏览器 JS 渲染出的 AI Overview 卡片，两者完全割裂。
- **解法**：在统一 ReAct 循环中赋予 Agent `observe_screen` 能力——当纯文本 `web_search` 存在信息缺口或需要核验浏览器实时画面时，Agent 可直接发起一次 960p 采屏读取浏览器里的真实内容。

---

### 坑 4：Bing RSS 中文市场偏置导致国际评测榜单搜不到

- **现象**：即便 Agent 用英文搜 `"Step 5 Artificial Analysis score"`，返回的前 5 条依然是中文官网和百度百科。
- **根因**：`web_tools.rs` 早期写死了 `setlang=zh-Hans&mkt=zh-CN`，导致纯英文技术/榜单检索被强行拉回中文区域索引。
- **解法**（`crates/core/src/web_tools.rs`）：自动根据查询词是否为纯 ASCII 切换 `en-US` / `zh-CN` 市场参数。

---

## 二、视觉感知与端侧模型篇

### 坑 5：纯文字 OCR 的死穴——小红书动态热词搜索框与 Chrome 稀疏 UIA

- **现象**：让 Agent 在小红书首页搜索 `stepfun`，Agent 找不到搜索框。
- **根因**：
  1. 小红书网页版顶部搜索框里根本没有「搜索」二字，显示的是动态热词占位符 **`+ 谢谢电影2026`** 和右侧 AI 按钮 **`问点点`**；
  2. Chrome 对复杂 SPA 网页默认不向 Windows UIA 暴露完整 `<input>` 节点；
  3. **纯文字 OCR 的信息论天花板**：OCR 只认识“字”，不认识“控件形态（圆角输入框、按钮底色、无字图标）”，扫出 `谢谢电影2026` 无法判断它是输入框还是正文。
- **解法**（Phase 2 + v3 双保险）：
  1. 接入端侧 **OmniParser v2 (`icon_detect` YOLO ONNX)**，从视觉几何形态直接框出所有输入框、按钮与无字图标，与 OCR 文本融合后升级为 `vision_input` / `vision_control` / `vision_icon` 一等控件并烘焙 `#id` SoM 框；
  2. 在发往多模态模型的 960p 截图上实时叠加 **`100px` 坐标标尺网格**（`crates/core/src/som.rs`，耗时 `<1ms`），让模型可直接从刻度读出精准 `(x, y)` 像素坐标。

---

### 坑 6：Text-First 策略在浏览器工具栏上的“假富文本”误判

- **现象**：开启 Text-First 压缩后，操作 Chrome 时模型完全看不到网页正文。
- **根因**：Chrome 顶部标签栏与地址栏自带 15+ 个 UIA 控件，满足了旧版自适应 OCR 跳过条件（`elements.len() >= 8`）以及 Text-First 免发图条件（`tier1 + tier2 >= 6`），导致**既跳过了网页 OCR 又跳过了截图**，模型只看得见浏览器外壳。
- **解法**：
  - 在需要视觉感知的回合强制开启端侧 OCR（`force_ocr: true`）；
  - 结合 `8×4` 视频级脏块帧差缓存，在保证网页正文 100% 可见的同时把静态/局部帧开销压至 `20ms ~ 316ms`。

---

### 坑 7：PP-OCRv5 模型选错版本（84MB 服务端 vs 4.6MB 移动端）与预处理 4 连坑

- **现象**：首次接入 ONNX OCR 时，冷帧耗时高达 **1,773 ms**，且识别结果支离破碎（`['日中', 'Gemimi', '小']`）。
- **根因排查出 4 个叠加问题**：
  1. **权重版本过大**：最初从社区聚合库拉到的是 84MB `det.onnx` + 80MB `rec.onnx`（服务端大模型），换为官方 `PaddlePaddle/PP-OCRv5_mobile_*` 后仅 **4.60 MB + 15.77 MB**（并直接从配套 `inference.yml` 提取 18,383 词表保证 CTC 索引 1:1 严格对齐）；
  2. **通道顺序反转**：PaddleOCR Det/Rec 期望 **BGR** 输入，误喂了 RGB；
  3. **DBNet 字符碎片未合并**：4-连通域 BFS 直接输出单个字块，未按同行水平间距合并成完整行；
  4. **未按宽度排序分批 + 最近邻缩放锯齿**：把 1 条 600px 长行和 11 条 80px 短行混在一个 batch 里，强制全部 pad 到 640px 浪费 8× 算力，且最近邻插值导致小字号笔画断裂。
- **解法**（`crates/core/src/vision_onnx.rs`）：
  - 改用官方 20MB PP-OCRv5 Mobile + 原生 BGR 输入 + 同行水平合并 + **双线性插值缩放** + **按宽高比排序后再分批（Batch=8）**；
  - 实测冷帧 OCR 从 **1,773 ms 骤降至 506 ms**，配合 `8×4` 脏块缓存热帧 **20 ms**（局部 Dirty-ROI **149 ms**）。

---

### 坑 8：软件层感知从 250ms 压到 29~41ms 的 6-Clock 拆解优化

- **背景**：最初 Debug 编译下完整一帧 `observe` 耗时 **250.8 ms**，通过 6-Clock 微基准拆解（`capture / scale / uia / ocr / jpeg / total`）逐项压榨：
  - Release SIMD 优化 + `[profile.dev.package.win-cua-core] opt-level = 3`；
  - D3D11 Staging Texture 复用 + 零拷贝融合整数裁剪缩放；
  - UIA 单次 `CacheRequest` + `UIA_IsOffscreenPropertyId` 离屏剪枝；
  - 静态帧 JPEG 字节缓存与 WIC `quality = 0.60~0.62`；
  - 实测 1280p 热帧 P50 降至 **29~41 ms**，960p+坐标网格仅 **36 ms（52.4 KB）**，ROI 800×600 仅 **6~10 ms**。

---

## 三、大模型协议与推理稳定性篇

### 坑 9：长思考模型 60 秒非流式网关强制断连

- **现象**：调用 `step-5` 时频繁在第 2~5 步报错 `connection closed before message completed`。
- **根因**：思考型大模型单步思考容易超过 60 秒；非流式（`stream: false`）请求在等待期间 TCP 连接无字节流动，触发 API 网关 60 秒空闲断连。
- **解法**（`ui-tauri/src-tauri/src/agent.rs`）：全局改用 **SSE 流式请求（`stream: true`）** + 复用 HTTP/1.1 连接池（25s 空闲淘汰防半开连接）+ 3 次退避重试 + 完整底层错误链透出 + 实时检查 `cancel` 标志。

---

### 坑 10：推理模型流式输出偶发“吞掉 JSON 外层前缀”

- **现象**：`step-5` 在第 3 步规划出 4 条非常精准的动作，但报错 `trailing characters at line 1 column 76`，原始输出直接从 `{"type":"web_search",...},{"type":"web_fetch",...}]}` 开始，缺少开头的 `{"thought":...,"actions":[`。
- **根因**：部分推理模型在从 `reasoning_content` 切换至 `content` 正文流时，偶发丢失外层 JSON 包装前缀。
- **解法**：在 `parse_agent_decision_tolerant` 中增加数组包装自动补全与平衡花括号动作提取，零额外延迟直接无损恢复全部 `actions`。

---

### 坑 11：`#[serde(default)]` 空壳静默解析吞掉最终报告，交付变成“任务已完成”

- **现象**：小红书实机任务前两步成功切到搜索页，第 3 步模型思考 9 秒后，交付文档里竟然只写着 5 个字：`任务已完成`。
- **根因**：`AgentDecision` 的 4 个字段（`thought / done / reply / actions`）全部标注了 `#[serde(default)]`。当模型最终输出非标准字段名（如 `{"titles": [...]}` / `{"summary": "..."}`）或纯 Markdown 文本中夹杂 `{...}` 时，`serde_json` 静默解析出一个**全空对象** `{ thought: "", done: false, reply: "", actions: [] }`；主循环看到 `actions.is_empty()` 便误判完成并填入了保底文案 `"任务已完成"`。
- **解法**（`ui-tauri/src-tauri/src/agent.rs`）：
  1. 严格拒绝全空 `AgentDecision`（必须至少含非空 `actions` / `reply` / `thought` 之一）；
  2. 自动映射常见最终回复字段别名（`answer / summary / content / result / message / titles / items`）；
  3. 若模型直接输出纯 Markdown 总结（不含 `"type"` 动作字段且长度 ≥ 20），直接完整挽救为 `done: true` 的交付正文，并保留 1 次自动格式重试。

---

## 四、Windows 底层执行与安全边界篇

### 坑 12：为什么“不能直接打字”——`DryRun` / `Background (PostMessageW)` 在现代浏览器上全失效

- **现象**：用户反馈软件打开了网页却死活不在页面里点击、打字或按回车。
- **根因**：
  1. 早期默认 `DryRun`（仅演练不执行）；
  2. 改为默认 `Background` 后，底层 `PostMessageW` 在未绑定特定传统 Win32 窗口时直接拒绝点击/打字，且永远禁止按键（如 `Enter`）；更重要的是，**Chrome / Edge / Electron（微信、小红书网页版、飞书）全部忽略 `PostMessageW(WM_CHAR)`**。
- **解法**：
  - 将默认模式切换为 **`Drive`（`SendInput` 实机接管）**，由 `Esc×2` 急停 + 人工接管即停 + 高危审批门兜底安全；
  - 若用户手动切回 `Background` 且未绑定窗口，前端直接展示醒目提示条与一键切换按钮；
  - 同时保留 **UIPI 提权检测**：若目标窗口（如 Chrome）以管理员身份运行而 WinCUA 为普通权限，顶部会明确标出 `[管理员]` / `uipi-blocked` 提示原因。

---

### 坑 13：点击输入框后立刻打字/粘贴丢字与 `Ctrl+V` 剪贴板过早恢复

- **现象**：单步宏批处理 `[click, type("stepfun"), paste("中文"), press("enter")]` 在 Chromium/React 输入框中偶发漏字或粘出旧剪贴板内容。
- **根因**：
  1. `click` 与 `type` 之间 0ms 间隔，React 输入框尚未获得焦点；
  2. `drive_press("ctrl+v")` 将 4 个键事件合并在同一次 `SendInput` 调用中发送，部分 Chromium/Electron 窗口会漏识别组合键；
  3. `drive_paste` 发完 `Ctrl+V` 仅等待 60ms 就恢复了旧剪贴板，而浏览器异步读取 `CF_UNICODETEXT` 需要 80~150ms。
- **解法**（`crates/core/src/input.rs` & `lib.rs`）：
  - `act_batch` 在 `Click/Focus → Type/Paste/Press` 之间自动插入 **160 ms** 焦点稳定期，`Type/Paste → Press` 之间插入 **80 ms**；
  - `drive_press` 对组合键采用**分步修饰键时序**（`Ctrl Down → 15ms → V Down → 12ms → V Up → 15ms → Ctrl Up`）；
  - `drive_paste` 剪贴板恢复延时提高到 **180 ms**，经实机窗口验证中英文输入与粘贴 100% 落框。

---

### 坑 14：Tauri v2 主线程同步调用 UIA 触发自身窗口 `WM_GETOBJECT` 死锁（未响应）

- **现象**：点击前端 `Observe` 按钮，整个 Tauri 桌面窗口瞬间卡死“未响应”。
- **根因**：同步 `#[tauri::command]` 占住了 Tauri UI 主线程，同时后台线程里的 `IUIAutomation::ElementFromHandleBuildCache` 向当前前台窗口（恰好是 WinCUA 自己！）发送同步 `WM_GETOBJECT` 消息，形成经典跨线程互等死锁。
- **解法**：所有引擎相关 Tauri 命令全面改为 `async fn` + `tauri::async_runtime::spawn_blocking`，且全屏 UIA 枚举时主动跳过自身 PID。

---

### 坑 15：Windows Graphics Capture 常驻黄色采屏边框与多实例残留

- **现象**：任务早已结束，甚至关掉窗口后，显示器四周依然挂着 Windows 黄色录屏/采屏边框，用户感觉屏幕一直在被监视。
- **根因**：
  1. `GraphicsCaptureSession` 为追求热帧性能长期保持打开未关闭；
  2. 关闭主窗口时程序退到系统托盘未退出，且允许重复启动多个实例。
- **解法**（`crates/core/src/capture.rs`, `probe.rs`, `main.rs`）：
  - 在 **3 秒空闲超时**、单次手动 `Observe` 完成、Agent 任务结束以及 `WindowEvent::CloseRequested` 时立即调用 `release_capture()` 释放全部 WGC 会话；
  - 引入 Win32 命名互斥锁 `CreateMutexW("Local\\WinCUA_Desktop_SingleInstance")` 禁止多实例并存，关闭主窗口直接彻底退出进程。

---

### 坑 16：Path-A 受限 CLI 沙箱黑名单误伤正常参数与中文 UTF-8 截断 Panic

- **现象**：执行只读无害命令 `Get-Date -Format yyyy-MM-dd` 被硬黑名单拦截，提示命中 `"format "`。
- **根因**：黑名单里写了过宽的子串 `"format "`，误伤了 PowerShell 合法参数 `-Format `；此外直接对 `String` 调用 `truncate(16384)` 在中文多字节字符边界上存在 Panic 风险。
- **解法**（`crates/core/src/cli_sandbox.rs`）：将磁盘格式化拦截精确化为 `format-volume / format.com / format c: / d: / e:`，并实现 UTF-8 字符边界安全截断。

---

## 五、桌面前端与交付体验篇

### 坑 17：Fluent UI v9 `<Card>` 在纵向 Flex 滚动容器中被压扁裁切

- **现象**：意图拆解卡片与任务交付结果卡片明明已经渲染了完整内容，在界面上却被挤成 20px 高的细条，正文完全不可见；步骤标题 `步骤 2` 与 `减熵 -98%` 徽章错位折行，动作 JSON 溢出卡片边界。
- **根因**：Fluent UI v9 `<Card>` 默认带有 `flex-shrink: 1` 与 `overflow: hidden`，直接作为 `display: flex; flex-direction: column; overflow-y: auto` 滚动容器的子节点时，会被下方步骤列表按比例压缩并裁剪内容。
- **解法**（`StepTimeline.tsx` & `App.tsx`）：
  - 滚动容器改为普通块级流（`overflowY: 'auto'`），内部再包一层 `flex-column` 栈，所有卡片强制 `flexShrink: 0`；
  - 步骤头徽章与耗时全部加 `whiteSpace: 'nowrap'` + `flexWrap: 'wrap'`，JSON 块加 `wordBreak: 'break-all'`。

---

### 坑 18：长交付文档挤在窄侧边栏里且缺少可外开链接

- **现象**：Agent 调研完成后输出几百字 Markdown 报告，挤在右侧窄栏里阅读困难，且用户希望任务结束能直接拿到一个可打开/分享的文档链接。
- **解法**（`config.rs`, `tools.rs`, `DeliverableViewer.tsx`, `App.tsx`）：
  - 后端在每次任务产出交付正文时，自动将报告归档为独立离线样式 **HTML** 与 **Markdown** 文件（`%APPDATA%\WinCUA\reports\report_<run_id>.html`）；
  - 主界面左侧新增 **`实时画面` / `交付文档`** 双标签页，任务汇总完成自动切到宽屏排版阅读器；
  - 报告内所有参考来源链接与底部 **`file:///...` 文档链接** 均通过原生 `ShellExecuteW`（`open_external` / `reveal_path`）一键在系统浏览器打开或定位目录。

---

## 延伸阅读

- [竞品与参考架构调研：`MiG-NJU/MiniSkydive` 工程思路拆解与 OpenCUA 融合评估](./MINISKYDIVE_ENGINEERING_NOTES.md)
