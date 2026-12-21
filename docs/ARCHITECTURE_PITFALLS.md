# OpenCUA (WinCUA) 路径设计与工程踩坑全记录

本文档完整记录了 OpenCUA 从 Windows Computer-Use 极简骨架（v0.1）演进到统一自主 ReAct Agent + 端侧视觉感知 + Step Code 双形态插件（`v0.6.2-beta`）过程中，在**系统底层、感知层、决策路由、模型协议、长程记忆、执行时序、插件协同与前端交互**等维度踩过的 **27 个真实工程深坑**、根因定位、最终落地方案，以及沉淀出的 **5 条核心工程铁律**。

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
6. [流式 DSL、长程记忆、微信实机与 Step Code 插件实战篇](#六流式-dsl长程记忆微信实机与-step-code-插件实战篇)
   - [坑 19：模型滑回原生 XML / 全角 DSML 工具标签，Pass 4 兜底将其误判为 `done=true`](#坑-19模型滑回原生-xml--全角-dsml-工具标签pass-4-兜底将其误判为-donetrue)
   - [坑 20：Windows Foreground Lock 与微信 4.0 多辅助窗/托盘隐藏导致“只扫描不打字”](#坑-20windows-foreground-lock-与微信-40-多辅助窗托盘隐藏导致只扫描不打字)
   - [坑 21：2K 屏压成 `960×540` 全屏截图糊字 + 右侧控制台“镜中镜无限套娃（Droste Effect）”](#坑-212k-屏压成-960540-全屏截图糊字--右侧控制台镜中镜无限套娃droste-effect)
   - [坑 22：单次 `cua_act` 盲塞 9 步宏、缺少点击落点回显与两段式往返延迟](#坑-22单次-cua_act-盲塞-9-步宏缺少点击落点回显与两段式往返延迟)
   - [坑 23：超过 8 步就失忆、多轮大图触发上下文压缩，以及 30 步不够用 vs 100 步怕死循环](#坑-23超过-8-步就失忆多轮大图触发上下文压缩以及-30-步不够用-vs-100-步怕死循环)
   - [坑 24：`observe()` 三处复制粘贴的覆盖层分支导致新帧漏画 100px 坐标网格](#坑-24observe-三处复制粘贴的覆盖层分支导致新帧漏画-100px-坐标网格)
   - [坑 25：模型吐出 `cmd+l` 被映射成 `Win+L` 差点锁屏，以及 `[0..1]` 小数坐标未归一化](#坑-25模型吐出-cmdl-被映射成-winl-差点锁屏以及-01-小数坐标未归一化)
   - [坑 26：Web 控制台每 700ms 轮询阻塞单线程 Engine 导致重负载假死](#坑-26web-控制台每-700ms-轮询阻塞单线程-engine-导致重负载假死)
   - [坑 27：日志截断到 180 字符导致排查插件模型“不听话”像开盲盒](#坑-27日志截断到-180-字符导致排查插件模型不听话像开盲盒)
7. [可带去下一个项目的 5 条核心工程铁律](#七可带去下一个项目的-5-条核心工程铁律)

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

## 六、流式 DSL、长程记忆、微信实机与 Step Code 插件实战篇

> 本篇记录 2026-12-18 至 2026-12-21 期间，在嫁接 Freefall 流式行级 DSL、融合 MiniSkydive P0 工程特性、构建 Step Code 双通道 MCP 插件以及实机跑通小红书 / 微信 4.0（`Weixin.exe`）长程任务过程中踩过的真实深坑（对应 `v0.4.0-beta` ~ `v0.6.2-beta`）。

### 坑 19：模型滑回原生 XML / 全角 DSML 工具标签，Pass 4 兜底将其误判为 `done=true`

- **现象**：
  1. 在小红书长程任务跑到第 17 步（已经成功点开帖子、准备放大正文）时，模型突然输出 `<tool_call_24b82c79><action>inspect_region</action>...</tool_call_24b82c79>`，任务瞬间戛然而止；
  2. 后续又出现 DeepSeek / Step-5 风格的**全角竖线 DSML** 标签：`<｜｜DSML｜｜ calls><｜｜DSML｜｜ invoke name="inspect 180 190 760 300</｜｜DSML｜｜ parameter>...`，结果系统竟然直接把这段原始标签当成“最终交付文档”展示给用户。
- **根因**：
  1. 模型在十几步长上下文后发生**指令漂移**，从约定的简洁行级 DSL 滑回了预训练记忆里的原生工具调用格式（XML 或全角 `｜` DSML）；
  2. 更致命的是解析器的 **Pass 4 兜底逻辑**只排除了带 `"type"` 的 JSON，看到不包含 JSON 键的纯文本（实则是 XML/DSML 标签）就直接判定为 `done: true` 最终回复，既腰斩了任务又污染了交付文档。
- **解法**（`crates/core/src/command_dsl.rs`、`ui-tauri/src-tauri/src/agent.rs`）：
  1. 实现实时剥壳兼容：`parse_xml_tool_calls` 与 `unwrap_dsml_line` 直接把 `<tool_call_*>` 与 `<｜｜DSML｜｜ invoke ...>` 无损还原为内部动作（兼容半角 `|` 与全角 `｜` 变体）；
  2. 收敛单一真源守卫 `contains_unparsed_tool_markup()`：凡包含未解析工具标签的响应一律严禁进入 Pass 4 `done=true` 兜底，改为拦截并触发单次纠偏重试；
  3. 在每轮用户消息尾部追加轻量 `[FORMAT ANCHOR]` 近因格式提醒，对抗长上下文后的格式遗忘。

---

### 坑 20：Windows Foreground Lock 与微信 4.0 多辅助窗/托盘隐藏导致“只扫描不打字”

- **现象**：执行 `"打开微信，找到微信号 Zgh024358332 并发送你好"` 时，Agent 一连 8 步反复 `observe` 扫描屏幕却死活不输入文字；甚至明明调用了聚焦，日志返回了 `OK`，前台窗口却根本没切到微信。
- **根因排查出 4 层叠加陷阱**：
  1. **Windows Foreground Lock 静默拒绝**：在 Step Code 无头 MCP 进程（无前台窗口）或最小化桌面端中调用 `SetForegroundWindow()`，Windows 默认会静默失败（只闪任务栏图标），而旧代码未核验 `GetForegroundWindow()` 就返回了 `OK`，导致模型以为微信已在前台；
  2. **微信 4.0（`Weixin.exe`）的多窗口与托盘特性**：新版微信桌面端存在多个极小的辅助/透明宿主窗（如 `300×40`），按枚举顺序匹配经常选中无效辅助窗；关闭到托盘时窗口被 `SW_HIDE` 隐藏，仅靠可见窗口枚举完全找不到；
  3. **进程名后缀漏匹配**：用户或模型常传 `Weixin.exe`，而内部 `process` 字段不带 `.exe`，导致精准匹配失败；
  4. **动作空间缺口**：MCP `cua_act` 早期只有 `open_app`，没有独立的 `focus_window` 原子动作。
- **解法**（`crates/core/src/probe.rs`、`crates/core/src/actions.rs`、`crates/server/src/mcp.rs`）：
  1. 升级 `ensure_window_in_front`：采用 `AttachThreadInput` 借壳当前前台线程 + `SW_RESTORE` + `HWND_TOPMOST / HWND_NOTOPMOST` 脉冲 + `BringWindowToTop` + 带独立 `dwExtraInfo` 标记的 Alt 键解锁（避免误触发自身 `human_intervened` 钩子），最后**强校验 `GetForegroundWindow() == hwnd`**，真切到前台才返回 `[verified foreground]`，否则明确报错；
  2. 引入 `find_target_including_minimized` 与**最大有效面积打分**（过滤 `<240×160` 的微型辅助窗），并统一剥离 `.exe` 别名后缀；若窗口已藏入托盘则通过开始菜单快捷方式单实例唤醒；
  3. 为 `cua_act` 补齐 `focus_window` 原子动作，并在微信 4.0 实机通过 `[verified foreground]` 验收。

---

### 坑 21：2K 屏压成 `960×540` 全屏截图糊字 + 右侧控制台“镜中镜无限套娃（Droste Effect）”

- **现象**：通过新增的 MCP 抓包还原模型实际看到的输入图后震惊地发现：
  1. 在 `2560×1440` 显示器上，默认全屏缩到 `960×540`（`quality=0.62`）后，微信联系人列表和聊天框里的中文字被压成不到 `4~5 px` 的模糊色块，模型根本看不清是谁的聊天窗——实测中模型差点把 `"你好"` 发进了一个 441 人的工作大群；
  2. 当 Step Code 窗口在屏幕右侧并打开了 CUA 实时画面控制台时，全屏截图会把**右侧控制台里上一帧的缩略图一起截进去**，形成层层嵌套的“镜中镜（Droste Effect）”，模型被画面里多个叠影微信窗口彻底误导。
- **根因**：全屏采屏是典型的“低信噪比输入”——有效目标窗口可能只占屏幕 1/3 面积，却要为其余 2/3 无关桌面和嵌套控制台付出高额分辨率折扣。
- **解法**（`crates/core/src/lib.rs`、`crates/server/src/mcp.rs`、`crates/server/src/index.html`）：
  1. 引入 **`auto_window_capture`（默认开启）**：当 `focus_window` / `open_app` 锁定或当前前台存在非宿主业务窗口（自动跳过 Step Code / WinCUA 自身窗口）时，自动切换为**单窗口 WGC 1:1 高清采屏**，从根源消灭镜中镜套娃并让中文字清晰度提升数倍；
  2. 将全屏保底默认分辨率提升至 `1280px`、JPEG 质量提升至 `0.82`（仍保持 `<90ms` 采屏与可控体积），并在右侧控制台提供可视化开关。

---

### 坑 22：单次 `cua_act` 盲塞 9 步宏、缺少点击落点回显与两段式往返延迟

- **现象**：
  1. 抓包发现外部大模型经常在**一次** `cua_act` 调用里一口气盲塞 8~9 个串行动作（点搜索框 → 粘贴 → 回车 → 点结果 → 点输入框 → 粘贴 → 发送），只要第 2 步点偏 15 像素，后面 7 步全部在错误窗口里瞎点；
  2. 模型点偏后，因为下一帧截图上没有任何“上次到底点在哪”的标记，模型不知道自己偏了多少，继续往同一个错误坐标点；
  3. 早期插件版把 `cua_act` 和 `cua_observe` 拆成两次独立 MCP 工具调用，每次操作都要白跑两轮 LLM 往返。
- **解法**（借鉴 `MiG-NJU/MiniSkydive` 工程思路，`crates/core/src/som.rs`、`crates/core/src/lib.rs`、`crates/server/src/mcp.rs`）：
  1. **硬上限批处理守卫**：`cua_act` 单次超过 **5 步**直接拒绝并提示拆分为“聚焦/输入 → 看图确认 → 下一步”的短步闭环；
  2. **红白十字准星落点回显（`som::draw_click_marker`）**：每次点击后记录 `(last_click_x, last_click_y)` 并在下一帧视觉图上绘制高对比红白准星，形成“看落点 → 微调偏移”的闭环纠偏；
  3. **原子化 `cua_act`（`ActAndObserve`）**：一次工具调用内部自动完成“执行动作 → UI 稳定等待 → 截回最新状态图 → 释放 WGC 黄框”，直接砍半 MCP 轮次并减少半秒级往返开销。

---

### 坑 23：超过 8 步就失忆、多轮大图触发上下文压缩，以及 30 步不够用 vs 100 步怕死循环

- **现象**：
  1. 桌面版历史轨迹采用无状态 `.take(8)` 滑窗，一旦跨应用任务超过 8 步，模型完全忘记第 1~3 步已经记下的信息（比如前几篇小红书帖子标题），开始原地重复翻页；
  2. Step Code 插件版虽然客户端自己维护长对话，但几轮高清截图撑爆上下文后会触发客户端 **Compaction（自动摘要压缩）**，早期搜集到的关键字段同样会被洗丢；
  3. 固定 `max_steps = 30` 对复杂多步任务明显捉襟见肘，但简单把上限拉到 `100` 又怕模型卡死时白白空转 100 步。
- **解法**（`crates/core/src/notebook.rs`、`crates/core/src/step_governor.rs`）：
  1. **共享外置记忆 `TaskNotebook`（双端同步）**：
     - 提供永不被滑窗驱逐的 `plan`（分步计划）、`check`（完成度勾选）与 `note`（KV 事实笔记）状态锚点；
     - 桌面版将 8 步之前的老轨迹压缩为 1 行极简历史摘要，绝不裸丢；
     - 插件版新增第 8 个 MCP 工具 `cua_notebook`（`set_plan / check / note / read / clear`），即使宿主触发上下文 Compaction，仍可无损读回全部事实与完成进度，并在右侧控制台新增实时可交互的「进度与笔记」看板；
  2. **自适应步数治理器 `StepGovernor`**：
     - 上限开放至 `100` 步，支持智能续步（默认预算用尽且有正向进展时自动 `+15` 续命直至上限）；
     - 叠加**双重 4 步熔断**（连续 4 步画面无变化或连续 4 步重复同类动作强制介入/终止）与**最后 3 步 `FINAL BUDGET` 收尾倒计时**，引导模型优雅总结交付而非硬超时截断。

---

### 坑 24：`observe()` 三处复制粘贴的覆盖层分支导致新帧漏画 100px 坐标网格

- **现象**：引入静态帧 JPEG 缓存后，偶然发现热帧上能看到 100px 坐标标尺网格，但刚变化后的全新首帧上**坐标网格神秘消失了**，导致模型在关键转折帧失去了坐标刻度参照。
- **根因**：`WinCuaEngine::observe()` 中存在 3 处几乎一模一样但互相独立的“画 SoM / 画网格 / 画点击准星 / JPEG 编码”代码分支（缓存命中分支、新帧编码分支、无缓存直出分支），新增 `draw_grid` 时漏改了新帧分支。
- **解法**（`crates/core/src/lib.rs`）：彻底消除 3 处拷贝分支，收敛为唯一一条**统一的叠加层渲染 + JPEG 缓存管线**，所有可视化叠加（SoM 框、100px 网格、红白点击准星）走单一真源路径。

---

### 坑 25：模型吐出 `cmd+l` 被映射成 `Win+L` 差点锁屏，以及 `[0..1]` 小数坐标未归一化

- **现象**：
  1. 大模型在预训练语料里习惯了 macOS 浏览器快捷键，在 Windows 上脱口而出 `press("cmd+l")` 想聚焦地址栏；旧键盘映射把 `cmd` 机械翻译成 `VK_LWIN`，执行 `Win+L` **直接触发 Windows 锁屏**，彻底打断实机任务；
  2. 部分 VLM 会输出 `[0.0, 1.0]` 归一化的相对小数坐标（如 `click 0.52 0.38`），被直接截断成整数像素 `(0, 0)` 点到屏幕左上角。
- **解法**（`crates/core/src/input.rs`、`crates/core/src/command_dsl.rs`、`crates/core/src/lib.rs`）：
  1. `normalize_chord_vks`：组合键场景下自动把 `cmd+` / `meta+` / `super+` 安全翻译为 `ctrl+`（仅保留单按 `win` 键呼出开始菜单），并保证任何错误退出路径都会发送修饰键 `KEYUP` 防止卡键；
  2. `normalize_frame_coord`：自动识别 `(0.0, 1.0]` 小数坐标并按当前帧物理宽高无损换算为精准像素坐标。

---

### 坑 26：Web 控制台每 700ms 轮询阻塞单线程 Engine 导致重负载假死

- **现象**：Step Code 右侧内嵌控制台在后台执行端侧 OCR 或连续多步操作期间，频繁出现页面转圈卡顿、开关点不动、抓屏预览停滞数秒。
- **根因**：旧前端每 `700ms` 轮询一次 `/api/status`，而服务端单次请求会向单线程 `WinCuaEngine` 连发 **3 个同步 channel 消息**（查安全钩子态 + 查模型状态 + 查任务笔记）；一旦引擎正在执行 500ms 级端侧推理或动作等待，HTTP 轮询线程就被死死排在后面堆积。
- **解法**（`crates/server/src/main.rs`、`crates/server/src/index.html`、`crates/core/src/lib.rs`）：
  1. 将安全状态（`safety_status()`）与 WGC 采屏态改为**无锁原子读（`AtomicBool`）**，启动时缓存 `vision_status`，笔记列表按单调递增版本号 `nb_rev` 做增量跳过——`/api/status` 热路径实现**零 Engine 线程排队**；
  2. 同步将右侧 Web 控制台重构为 Google Material Design 3 风格（悬停控件高亮叠框、点击涟漪反馈、MD3 Switch + Snackbar 自动保存）。

---

### 坑 27：日志截断到 180 字符导致排查插件模型“不听话”像开盲盒

- **现象**：用户反馈 Step Code 插件端经常出现莫名其妙的指令遵循偏差（乱点、漏传参数、不看图盲操），但旧控制台的事件日志为了省版面把每条参数和返回体都硬截断到 `180` 字符，根本看不到模型发来的完整 JSON-RPC 参数、实际发给模型的图片尺寸，也无从判断究竟是模型智商问题、Prompt 问题还是底层执行 bug。
- **根因**：缺乏类似网络抓包器（Wireshark / DevTools Network）的**全量 MCP 线级黑匣子**。
- **解法**（`crates/server/src/trace.rs`、`crates/server/src/mcp.rs`、`crates/server/src/index.html`）：
  - 在 `win-cua-server` 内置全量无截断 MCP JSON-RPC 抓包记录器，实时双向落盘至 `%APPDATA%\WinCUA\mcp_trace.jsonl`（8MB 自动轮转，图片 base64 保留元信息与预览摘要不撑爆磁盘）；
  - 开放 `/api/trace` 接口并在右侧控制台新增 **「抓包」** 专属标签页——正是靠这个抓包器，我们在几分钟内就一眼定位了「2K 压 960p 糊字 + 镜中镜套娃 + 一次塞 9 步宏」三大元凶。

---

## 七、可带去下一个项目的 5 条核心工程铁律

把这 27 个坑全部压缩成未来做任何 Computer-Use / 多模态 Agent 项目都可直接复用的五条底层原则：

1. **先可观测，再调 Prompt（Observability First）**
   没有全量无截断的线级抓包（工具原始入参 + 模型实际看到的真实像素图），90% 的“模型不听话”排查都是在盲猜；一旦看见模型真实收到的那张糊图，根因往往 30 秒就能水落石出。
2. **OS 级动作必须“执行后真核验”，永不轻信 API 返回值**
   Windows 的 `SetForegroundWindow` 静默被锁、`PostMessageW` 被 Electron 无视、点击后焦点未就绪、剪贴板异步读取竞态都会“无报错但没生效”。每一个关键系统调用都要有显式核验（如 `GetForegroundWindow() == hwnd`）或视觉回显（如红白点击准星）。
3. **视觉输入的信噪比，比盲目换更贵的模型更值钱**
   单窗口 1:1 高清聚焦采屏（消灭无关背景与镜中镜套娃）+ 100px 坐标标尺 + 端侧视觉控件检测，带来的准确率跃升远高于在全屏糊图上反复改写 2,000 字 Prompt。
4. **把“记忆、进度、安全、熔断”外置到确定性代码，不要赌模型的注意力**
   长上下文一定会遗忘、漂移或触发宿主 Compaction。计划/完成度/事实笔记（`TaskNotebook`）、步数续命与死循环熔断（`StepGovernor`）、批处理步数上限、原生工具标签兜底、硬件急停必须写在确定性的运行时代码里。
5. **单核心驱动多形态（Single Core, Multiple Surfaces）**
   将采屏、端侧视觉、聚焦与键鼠执行、记忆与治理全部沉淀在无 UI 依赖的 `win-cua-core`，上层同时驱动独立 Tauri 桌面端与 Step Code MCP 插件端。任何一次底层修复（如微信 4.0 聚焦或防锁屏映射）都能双端零漂移同步生效。

---

## 延伸阅读

- [竞品与参考架构调研：`MiG-NJU/MiniSkydive` 工程思路拆解与 OpenCUA 融合评估](./MINISKYDIVE_ENGINEERING_NOTES.md)
