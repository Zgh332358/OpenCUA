#!/usr/bin/env python3
"""
WinCUA 长期监控与常态化工具调用压测实验脚本 (monitor_bench.py)

功能：
1. 常态化工具指令实验：打开微信、打开 Chrome 搜索 stepfun、打开记事本、打开 URL、复杂指令负例路由校验
2. 6-Clock 感知微基准压测：拆解 capture_ms / scale_ms / uia_ms / ocr_ms / jpeg_ms / jpeg_bytes / cache_hit
3. 历史日志自动排查：分析 %APPDATA%\\WinCUA\\history.json 与 telemetry.jsonl，定位软件层瓶颈
4. 支持 --watch <秒> 长期周期巡检并记录 JSONL 趋势日志

用法示例：
  python scripts/monitor_bench.py --once                  # 安全演练模式单次压测 + 日志排查
  python scripts/monitor_bench.py --once --live-tools     # 实机执行常态化工具调用（会真实打开软件/网页）
  python scripts/monitor_bench.py --watch 60              # 每 60 秒持续监控巡检
"""

import argparse
import json
import os
import statistics
import subprocess
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SERVER_RELEASE = ROOT / "target" / "release" / "win-cua-server.exe"
SERVER_DEBUG = ROOT / "target" / "debug" / "win-cua-server.exe"
LOG_DIR = ROOT / "bench_logs"


def http_json(url: str, payload=None, timeout: int = 15):
    data = json.dumps(payload).encode("utf-8") if payload is not None else None
    req = urllib.request.Request(
        url,
        data=data,
        headers={"Content-Type": "application/json"} if data is not None else {},
        method="POST" if data is not None else "GET",
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        return json.loads(resp.read().decode("utf-8"))


def wait_server(base: str, retries: int = 30) -> bool:
    for _ in range(retries):
        try:
            http_json(f"{base}/api/status", timeout=2)
            return True
        except Exception:
            time.sleep(0.15)
    return False


def run_tool_experiments(base: str, live_tools: bool):
    """Suite A: 常态化工具调用实验"""
    cases = [
        ("帮我打开微信", True),
        ("帮我打开chrome搜索stepfun", True),
        ("帮我打开浏览器搜索stepfun", True),
        ("打开记事本", True),
        ("打开 https://www.stepfun.com", True),
        ("按 ctrl+l", True),
        # 负例：复合/信息总结类或复杂多步视觉任务不应被快速通道误拦截，应进入意图拆解 / LLM 编排
        ("直接打开浏览器搜索minimax并且告诉我他们最近发了什么", False),
        ("在微信里给张三发一条消息说我晚点到", False),
    ]
    mode = "background" if live_tools else "dry-run"
    results = []
    for task, expect_fast in cases:
        t0 = time.perf_counter()
        resp = http_json(f"{base}/api/instant", {"task": task, "mode": mode})
        wall_ms = round((time.perf_counter() - t0) * 1000, 1)
        matched = bool(resp.get("matched"))
        batch = resp.get("batch") or {}
        ok = (matched == expect_fast) and (not matched or bool(batch.get("ok")))
        results.append(
            {
                "task": task,
                "mode": mode,
                "expect_fast": expect_fast,
                "matched": matched,
                "ok": ok,
                "engine_ms": resp.get("elapsed_ms", 0),
                "wall_ms": wall_ms,
                "label": resp.get("label", ""),
                "detail": batch.get("results", []),
            }
        )
        if live_tools and matched:
            time.sleep(0.4)
    return results


def run_perception_benchmark(base: str, iterations: int = 10):
    """Suite B: 6-Clock 感知流水线微基准压测"""
    # 1. Cold frame (1280px, UIA + Adaptive OCR + SoM + JPEG 0.62)
    cold = http_json(
        f"{base}/api/observe",
        {
            "display": 1,
            "include_uia": True,
            "include_ocr": True,
            "force_ocr": False,
            "draw_som": True,
            "max_width": 1280,
            "jpeg_quality": 0.62,
        },
    )

    # 2. Warm loop (10x adaptive observe)
    warm_samples = []
    for _ in range(iterations):
        r = http_json(
            f"{base}/api/observe",
            {
                "display": 1,
                "include_uia": True,
                "include_ocr": True,
                "force_ocr": False,
                "draw_som": True,
                "max_width": 1280,
                "jpeg_quality": 0.62,
            },
        )
        warm_samples.append(r["timings"])

    # 3. Forced WinRT OCR baseline
    forced_ocr = http_json(
        f"{base}/api/observe",
        {
            "display": 1,
            "include_uia": True,
            "include_ocr": True,
            "force_ocr": True,
            "draw_som": True,
            "max_width": 1280,
            "jpeg_quality": 0.62,
        },
    )

    # 4. 960px ultra-compact mode
    compact_960 = http_json(
        f"{base}/api/observe",
        {
            "display": 1,
            "include_uia": True,
            "include_ocr": True,
            "force_ocr": False,
            "draw_som": True,
            "max_width": 960,
            "jpeg_quality": 0.58,
        },
    )

    # 5. ROI 800x600 crop
    roi_800 = http_json(
        f"{base}/api/observe",
        {
            "display": 1,
            "roi": [0, 0, 800, 600],
            "include_uia": False,
            "include_ocr": False,
            "draw_som": False,
            "max_width": 800,
            "jpeg_quality": 0.62,
        },
    )

    def summarize(samples):
        totals = [s["total_ms"] for s in samples]
        caps = [s["capture_ms"] for s in samples]
        scales = [s["scale_ms"] for s in samples]
        uias = [s["uia_ms"] for s in samples]
        ocrs = [s["ocr_ms"] for s in samples]
        jpegs = [s["jpeg_ms"] for s in samples]
        bytes_list = [s["jpeg_bytes"] for s in samples]
        hits = sum(1 for s in samples if s.get("cache_hit"))
        return {
            "count": len(samples),
            "p50_total_ms": round(statistics.median(totals), 1),
            "p95_total_ms": round(sorted(totals)[max(0, int(len(totals) * 0.95) - 1)], 1),
            "avg_capture_ms": round(statistics.mean(caps), 1),
            "avg_scale_ms": round(statistics.mean(scales), 1),
            "avg_uia_ms": round(statistics.mean(uias), 1),
            "avg_ocr_ms": round(statistics.mean(ocrs), 1),
            "avg_jpeg_ms": round(statistics.mean(jpegs), 1),
            "avg_jpeg_kb": round(statistics.mean(bytes_list) / 1024, 1),
            "cache_hits": hits,
        }

    return {
        "cold_1280": cold["timings"],
        "cold_uia_count": len(cold["elements"]),
        "warm_1280_adaptive": summarize(warm_samples),
        "forced_ocr_1280": forced_ocr["timings"],
        "forced_ocr_lines": len(forced_ocr["ocr_lines"]),
        "compact_960": compact_960["timings"],
        "roi_800x600": roi_800["timings"],
    }


def analyze_appdata_logs():
    """Suite C: 自动排查 %APPDATA%\\WinCUA\\history.json 与 telemetry.jsonl"""
    appdata = Path(os.environ.get("APPDATA", ".")) / "WinCUA"
    hist_path = appdata / "history.json"
    tel_path = appdata / "telemetry.jsonl"
    report = {
        "history_runs": 0,
        "error_runs": 0,
        "telemetry_rows": 0,
        "findings": [],
    }

    if hist_path.exists():
        try:
            runs = json.loads(hist_path.read_text(encoding="utf-8"))
            report["history_runs"] = len(runs)
            obs_times, llm_times, act_times = [], [], []
            winr_fallbacks = 0
            dry_multi = 0
            for r in runs:
                if r.get("status") == "error":
                    report["error_runs"] += 1
                if r.get("mode") == "dry-run" and len(r.get("steps", [])) > 1:
                    dry_multi += 1
                for s in r.get("steps", []):
                    if s.get("observe_ms", 0) > 0:
                        obs_times.append(s["observe_ms"])
                    if s.get("llm_ms", 0) > 0:
                        llm_times.append(s["llm_ms"])
                    act_times.append(s.get("act_ms", 0))
                    for a in s.get("actions", []):
                        if a.get("type") == "press" and str(a.get("keys", "")).lower() in ("win+r", "win+s"):
                            winr_fallbacks += 1
            if obs_times:
                report["hist_avg_observe_ms"] = round(statistics.mean(obs_times), 1)
            if llm_times:
                report["hist_avg_llm_ms"] = round(statistics.mean(llm_times), 1)
            if winr_fallbacks > 0:
                report["findings"].append(
                    f"历史日志中出现 {winr_fallbacks} 次 Win+R/Win+S 启动软件，现已被 OpenApp/OpenUrl 快速通道替代（节省 10~60s/次）"
                )
            if dry_multi > 0:
                report["findings"].append(
                    f"历史日志中有 {dry_multi} 次 Dry-run 空转多步，现已通过 Prompt 规则与快速通道避免"
                )
        except Exception as e:
            report["findings"].append(f"读取 history.json 异常: {e}")

    if tel_path.exists():
        rows = []
        for line in tel_path.read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                rows.append(json.loads(line))
            except Exception:
                pass
        report["telemetry_rows"] = len(rows)
        if rows:
            fast_cnt = sum(1 for r in rows if r.get("fast_path"))
            report["telemetry_fast_path_ratio"] = f"{fast_cnt}/{len(rows)}"

    return report


def print_summary(snapshot):
    print("=" * 72)
    print(f"[WinCUA Monitor] {snapshot['timestamp']} | binary={snapshot['binary']}")
    print("-" * 72)
    print("1) 常态化工具调用实验 (Instant Fast-Path):")
    for c in snapshot["tools"]:
        flag = "PASS" if c["ok"] else "FAIL"
        tag = f"FAST {c['engine_ms']}ms" if c["matched"] else "-> LLM"
        print(f"   [{flag}] {tag:11s} | {c['task']}  ({c['label'] or '正确回落视觉规划'})")

    p = snapshot["perception"]
    w = p["warm_1280_adaptive"]
    print("-" * 72)
    print("2) 6-Clock 感知层软件耗时 (Release SIMD + 零拷贝 + 自适应 OCR + 静态缓存):")
    print(
        f"   Cold 1280px : total={p['cold_1280']['total_ms']}ms "
        f"(cap={p['cold_1280']['capture_ms']} scale={p['cold_1280']['scale_ms']} "
        f"uia={p['cold_1280']['uia_ms']} ocr={p['cold_1280']['ocr_ms']} "
        f"jpg={p['cold_1280']['jpeg_ms']} | {p['cold_1280']['jpeg_bytes']/1024:.1f}KB, UIA={p['cold_uia_count']})"
    )
    print(
        f"   Warm 1280px : P50={w['p50_total_ms']}ms P95={w['p95_total_ms']}ms "
        f"(cap={w['avg_capture_ms']} scale={w['avg_scale_ms']} uia={w['avg_uia_ms']} "
        f"ocr={w['avg_ocr_ms']} jpg={w['avg_jpeg_ms']} | {w['avg_jpeg_kb']}KB | cache_hits={w['cache_hits']}/{w['count']})"
    )
    f = p["forced_ocr_1280"]
    print(
        f"   Forced OCR  : total={f['total_ms']}ms (ocr={f['ocr_ms']}ms, lines={p['forced_ocr_lines']})"
    )
    c9 = p["compact_960"]
    print(
        f"   Compact 960 : total={c9['total_ms']}ms (scale={c9['scale_ms']} jpg={c9['jpeg_ms']} | {c9['jpeg_bytes']/1024:.1f}KB)"
    )
    roi = p["roi_800x600"]
    print(f"   ROI 800x600 : total={roi['total_ms']}ms ({roi['jpeg_bytes']/1024:.1f}KB)")

    lg = snapshot["logs"]
    print("-" * 72)
    print(
        f"3) 历史日志排查: runs={lg['history_runs']} errors={lg['error_runs']} "
        f"hist_avg_obs={lg.get('hist_avg_observe_ms', '-')}ms hist_avg_llm={lg.get('hist_avg_llm_ms', '-')}ms"
    )
    for finding in lg["findings"]:
        print(f"   * {finding}")
    print("=" * 72)


def main():
    parser = argparse.ArgumentParser(description="WinCUA 长期监控与软件层压测工具")
    parser.add_argument("--port", type=int, default=18770)
    parser.add_argument("--once", action="store_true", help="只跑一轮后退出")
    parser.add_argument("--watch", type=int, default=0, help="每 N 秒循环巡检一次")
    parser.add_argument("--live-tools", action="store_true", help="真实执行常态化工具（会打开微信/Chrome/记事本）")
    parser.add_argument("--iters", type=int, default=10, help="热帧采样次数")
    args = parser.parse_args()

    exe = SERVER_RELEASE if SERVER_RELEASE.exists() else SERVER_DEBUG
    if not exe.exists():
        print(f"未找到 win-cua-server.exe，请先执行 cargo build --workspace --release", file=sys.stderr)
        sys.exit(1)

    addr = f"127.0.0.1:{args.port}"
    base = f"http://{addr}"
    LOG_DIR.mkdir(parents=True, exist_ok=True)
    out_log = LOG_DIR / "monitor.jsonl"

    proc = subprocess.Popen(
        [str(exe), addr],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    try:
        if not wait_server(base):
            print("win-cua-server 启动超时", file=sys.stderr)
            sys.exit(1)

        while True:
            snapshot = {
                "timestamp": datetime.now().isoformat(timespec="seconds"),
                "binary": exe.parent.name,
                "tools": run_tool_experiments(base, args.live_tools),
                "perception": run_perception_benchmark(base, args.iters),
                "logs": analyze_appdata_logs(),
            }
            print_summary(snapshot)
            with out_log.open("a", encoding="utf-8") as f:
                f.write(json.dumps(snapshot, ensure_ascii=False) + "\n")

            if args.watch <= 0 or args.once:
                break
            time.sleep(args.watch)
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except Exception:
            proc.kill()


if __name__ == "__main__":
    main()
