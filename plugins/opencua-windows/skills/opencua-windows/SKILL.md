---
name: opencua-windows
description: Control the Windows desktop via OpenCUA MCP tools (screen capture with 100px grid, on-device OmniParser v2 + PP-OCRv5 OCR, lossless region zoom, and Drive/Background/Dry-run mouse & keyboard input) with a live Web Console for Step Code's right-hand Browser panel.
---

# OpenCUA Windows (Step Code Plugin)

Use the `opencua` MCP server tools whenever the user asks to inspect or operate Windows desktop applications, websites in their local browser (e.g., Xiaohongshu, WeChat, desktop apps), or open the live CUA console.

## 1. Live Console in Step Code's Right Panel

`opencua` automatically hosts a local Web Console (default `http://127.0.0.1:18765`).
- Call `cua_console_info` at the start of a session (or when the user asks for the console) to retrieve the exact `console_url`, current execution mode (`dry_run` / `background` / `drive`), and ONNX vision readiness.
- Remind the user they can open Step Code's right-hand **浏览器 (`Ctrl+T`)** tab and navigate to `console_url` to watch live screenshots, toggle `演练 / 后台 / 接管` modes, monitor MCP actions, or trigger `Esc×2` safety controls.

## 2. Fast & Accurate Observe → Act Loop

1. **Direct OS launch + crisp single-window capture**:
   - When operating a desktop app (e.g. `微信` / `Weixin.exe`), start with `cua_act(mode="drive", actions=[{"type":"open_app","name":"微信"}])` (or `focus_window`). OpenCUA **automatically captures ONLY that target window** at crisp resolution (4× sharper Chinese text, zero Step Code mirror distraction) and tells you `[WINDOW-SCOPED FRAME]` with exact frame dimensions!
   - All `[x, y]` coordinates in your next `cua_act` call match that window-scoped image directly. Pass `target: "fullscreen"` only when you actually need the entire monitor.
2. **Small verified batches (1–4 actions max)**:
   - NEVER cram > 5 actions into one `cua_act` call (hard-rejected). Keep each batch to 1–4 deterministic actions so you verify the new screenshot before proceeding.
   - Before typing or sending a message in WeChat, **read the top chat header** in the window-scoped screenshot to confirm you opened the exact target person (NEVER send into a group chat by mistake!).
3. **Click, type, scroll & closed-loop crosshair correction**:
   - Coordinates `[x, y]` accept either frame pixels or fractional `[0..1]` ratios; macOS-style `cmd+...` chords auto-translate to `ctrl+...`.
   - After any click, the returned screenshot draws a **red-white crosshair** showing exactly where the click landed — check it immediately and adjust if slightly off-target.
   - Prefer `paste` over `type` for Chinese or non-ASCII text (clipboard-safe IME bypass).
   - Batch short deterministic sequences in one `cua_act` call (e.g. `click` search box → `paste` query → `press` `"enter"`).
   - Use `scroll` with negative `delta` (e.g. `-420`) to scroll down.
4. **Zoom in for dense/small text (Anti-Blind-Scan Rule)**: When reading long posts, comments, tables, or small fonts, call `cua_inspect_region(x, y, w, h)`. **NEVER call `cua_inspect_region` more than 2 times in a row** if the crop does not show your target (e.g. if Step Code's own window is covering the target app) — immediately call `cua_act` with `focus_window` / `open_app` to bring the target window to the front and inspect the full screenshot!
5. **Desktop messaging apps (WeChat `微信` / Feishu / DingTalk)**:
   - Use `focus_window` inside the same `cua_act` batch before `click`/`paste`/`press` so Step Code never steals focus mid-step (e.g. `focus_window "微信"` → `press "ctrl+f"` → `paste "<wechat_id>"` → `wait 600` → `press "enter"`).
   - Always use `paste` (not `type`) for Chinese text in Qt/WeChat input boxes, and confirm before clicking final Send on external messages.
5. **Anti-amnesia & completion anchor on multi-step / multi-page tasks (`cua_notebook`)**:
   - At the start of any multi-step task (e.g. browsing several posts, comparing pages, collecting structured fields), call `cua_notebook(action="reset", goal="...", plan=["step 1", "step 2", ...])`.
   - Before navigating away from any page or post, save extracted facts (titles, authors, metrics, URLs) via `cua_notebook(action="add_note", text="...")` and tick milestones via `cua_notebook(action="check", id=N)`.
   - Before writing your final answer, call `cua_notebook(action="get")` so 100% of collected facts are recovered accurately even if host context compaction occurred.

## 3. Safety & Cleanup

- Never click payment, delete, account-logout, or message-send buttons without explicit user confirmation.
- If `cua_act` reports `emergency_stop` (`Esc×2`), stop immediately and inform the user.
- After completing the user's task, call `cua_release_capture` so the Windows yellow screen-capture border disappears cleanly, then deliver a structured Markdown summary with all requested findings.
