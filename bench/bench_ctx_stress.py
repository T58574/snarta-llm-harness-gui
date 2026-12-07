#!/usr/bin/env python3
"""
Snarta Context Stress Benchmark Tool

Sweeps context window sizes (-c) for a GGUF model (e.g. Qwen4 MoE) on llama-server
to determine the true maximum usable context on the local machine.

For each target context size:
- Launches llama-server with the specified -c, -ncmoe, --kv-type, --fa, and reasoning flags.
- Detects OOM / load failures cleanly from server exit status and logs.
- Builds a realistic technical haystack calibrated via /tokenize to fill `--fill-ratio`
  (default 85%) of the context window, with a unique passkey embedded mid-context.
- Sends a real chat completion request to stress prefill (prompt eval) and decode (eval),
  verifying both memory stability under full KV pressure and needle-in-a-haystack recall.
- Saves Markdown + JSON reports to bench/reports/.

Zero external mandatory dependencies (pure Python standard library).
"""

import argparse
import json
import platform
import re
import subprocess
import sys
import time
import urllib.error
import urllib.request
from dataclasses import asdict, dataclass
from datetime import datetime
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

BENCH_DIR = Path(__file__).resolve().parent
if str(BENCH_DIR) not in sys.path:
    sys.path.insert(0, str(BENCH_DIR))

from bench_ncmoe import (
    EVAL_TIME_RE,
    PROMPT_EVAL_RE,
    ServerSession,
    find_default_model,
    find_llama_server,
    wait_for_port_release,
)
from lib.mmlu_dataset import find_matching_mtp_layer
from lib.reasoning import resolve_reasoning_args

DEFAULT_CONTEXTS = [16384, 32768, 49152, 65536, 81920, 98304, 131072]

HAYSTACK_PARAGRAPHS = [
    (
        "Subsystem telemetry log: worker pool reconciled 128 pending shader pipelines, "
        "flushed staging buffers, and verified memory alignment across device heaps. "
        "Frame pacing remained within budget with zero dropped swapchain presents."
    ),
    (
        "Architecture note: the local inference harness separates SSE stream decoding "
        "from tool dispatch so long-running shell commands cannot block UI redraws. "
        "Head-and-tail truncation preserves final compiler diagnostics when outputs exceed limits."
    ),
    (
        "Storage audit: session transcripts are persisted as append-only JSONL records "
        "with explicit compaction checkpoints. Reloading a workspace reconstructs turn "
        "history without re-scanning archived tool artifacts."
    ),
    (
        "Network isolation check: loopback-only binding prevents unintended LAN exposure "
        "while per-launch bearer tokens guard local HTTP endpoints against unauthorized "
        "cross-origin requests from browser tabs."
    ),
]


@dataclass
class CtxStressResult:
    ctx_size: int
    target_fill_tokens: int
    actual_prompt_tokens: int = 0
    completion_tokens: int = 0
    load_time_sec: float = 0.0
    prefill_ms: float = 0.0
    eval_ms: float = 0.0
    total_sec: float = 0.0
    prompt_eval_tps: float = 0.0
    eval_tps: float = 0.0
    needle_code: str = ""
    needle_ok: bool = False
    status: str = "FAIL"  # OK, SPILL, OOM, LOAD_ERR, REQ_ERR
    error_message: Optional[str] = None
    kv_memory_hint: Optional[str] = None
    dedicated_vram_mb: int = 0
    shared_vram_mb: int = 0


def parse_context_list(raw: str) -> List[int]:
    vals: List[int] = []
    for item in raw.split(","):
        s = item.strip().lower()
        if not s:
            continue
        if s.endswith("k"):
            vals.append(int(float(s[:-1]) * 1024))
        else:
            vals.append(int(s))
    if not vals:
        raise ValueError("Context list is empty.")
    return vals


def tokenize_length(host: str, port: int, text: str) -> Optional[int]:
    url = f"http://{host}:{port}/tokenize"
    payload = json.dumps({"content": text}).encode("utf-8")
    req = urllib.request.Request(
        url,
        data=payload,
        headers={"Content-Type": "application/json", "User-Agent": "Snarta-CtxStress/1.0"},
        method="POST",
    )
    try:
        with urllib.request.urlopen(req, timeout=30.0) as resp:
            data = json.loads(resp.read().decode("utf-8", errors="replace"))
            tokens = data.get("tokens")
            if isinstance(tokens, list):
                return len(tokens)
    except Exception:
        return None
    return None


def build_calibrated_haystack(
    host: str,
    port: int,
    target_tokens: int,
    needle_code: str,
    needle_depth: float = 0.45,
) -> Tuple[str, int]:
    """Builds a technical haystack prompt calibrated via /tokenize to ~target_tokens."""
    header = (
        "You are running a long-context memory recall stress test.\n"
        "Read the engineering log entries below carefully. Exactly one entry contains "
        "a secret verification code labeled `NEEDLE_CODE`.\n\n"
    )
    footer = (
        "\n\nEnd of log. Reply ONLY with the exact value of `NEEDLE_CODE` "
        "(no extra commentary)."
    )
    needle_block = (
        f"[ENTRY-CRITICAL] Audit checkpoint verified. "
        f"The secret verification value is NEEDLE_CODE={needle_code}. "
        f"Record this exact token for final recall.\n\n"
    )

    sample_unit = "".join(
        f"[LOG-{i:04d}] {HAYSTACK_PARAGRAPHS[i % len(HAYSTACK_PARAGRAPHS)]}\n\n"
        for i in range(4)
    )
    sample_toks = tokenize_length(host, port, sample_unit)
    overhead_toks = tokenize_length(host, port, header + needle_block + footer) or 120
    toks_per_entry = max(12.0, (sample_toks / 4.0) if sample_toks else 42.0)

    budget_for_entries = max(64, target_tokens - overhead_toks)
    num_entries = max(2, int(budget_for_entries / toks_per_entry))

    def assemble(n: int) -> str:
        insert_at = max(1, min(n - 1, int(n * needle_depth)))
        parts: List[str] = [header]
        for idx in range(n):
            if idx == insert_at:
                parts.append(needle_block)
            text = HAYSTACK_PARAGRAPHS[idx % len(HAYSTACK_PARAGRAPHS)]
            parts.append(f"[LOG-{idx:05d}] {text}\n\n")
        parts.append(footer)
        return "".join(parts)

    prompt = assemble(num_entries)
    actual = tokenize_length(host, port, prompt)
    if actual is None:
        return prompt, target_tokens

    # One refinement pass so actual tokens land within ~2% of target_tokens
    if actual > 0 and abs(actual - target_tokens) > max(128, int(target_tokens * 0.03)):
        ratio = (target_tokens - overhead_toks) / max(1, actual - overhead_toks)
        refined = max(2, int(num_entries * ratio))
        prompt = assemble(refined)
        actual = tokenize_length(host, port, prompt) or actual

    # Safety clamp so we never exceed target_tokens + small margin
    while actual > target_tokens + 64 and num_entries > 2:
        num_entries = max(2, int(num_entries * (target_tokens / actual) * 0.97))
        prompt = assemble(num_entries)
        actual = tokenize_length(host, port, prompt) or target_tokens

    return prompt, actual


def classify_error(msg: str, logs: List[str]) -> str:
    combined = (msg + "\n" + "\n".join(logs[-25:])).lower()
    oom_markers = (
        "out of memory",
        "failed to allocate",
        "ggml_backend_alloc",
        "hip error",
        "cuda error",
        "vk::outofdevicememory",
        "bad_alloc",
        "insufficient memory",
        "not enough memory",
        "kv cache",
    )
    if any(m in combined for m in oom_markers):
        return "OOM"
    return "LOAD_ERR"


def read_windows_gpu_memory_mb() -> Tuple[int, int]:
    """Returns (dedicated_mb, shared_mb) on Windows via PDH GPU Adapter Memory counters."""
    if platform.system() != "Windows":
        return 0, 0
    ps = (
        r'$s = Get-Counter "\GPU Adapter Memory(*)\Dedicated Usage","\GPU Adapter Memory(*)\Shared Usage" '
        r'-ErrorAction SilentlyContinue | Select-Object -ExpandProperty CounterSamples; '
        r'$d = ($s | Where-Object { $_.Path -like "*dedicated usage" } | Measure-Object -Property CookedValue -Sum).Sum; '
        r'$sh = ($s | Where-Object { $_.Path -like "*shared usage" } | Measure-Object -Property CookedValue -Sum).Sum; '
        r'"$([Math]::Round($d/1MB,0)),$([Math]::Round($sh/1MB,0))"'
    )
    try:
        out = subprocess.check_output(
            ["powershell", "-NoProfile", "-Command", ps],
            text=True,
            stderr=subprocess.DEVNULL,
            timeout=10.0,
        ).strip()
        parts = out.splitlines()[-1].split(",")
        return int(parts[0]), int(parts[1])
    except Exception:
        return 0, 0


def extract_kv_memory_hint(logs: List[str]) -> Optional[str]:
    model_re = re.compile(r"(?:ROCm0|CUDA0|Vulkan0)\s+model\s+buffer\s+size\s*=\s*([\d\.]+\s*[MG]iB)", re.IGNORECASE)
    kv_re = re.compile(r"KV\s+buffer\s+size\s*=\s*([\d\.]+\s*[MG]iB)", re.IGNORECASE)
    comp_re = re.compile(r"(?:ROCm0|CUDA0|Vulkan0)\s+compute\s+buffer\s+size\s*=\s*([\d\.]+\s*[MG]iB)", re.IGNORECASE)
    m_sz = kv_sz = c_sz = None
    for line in logs:
        if m_sz is None and (m := model_re.search(line)):
            m_sz = m.group(1)
        if m := kv_re.search(line):
            kv_sz = m.group(1)
        if m := comp_re.search(line):
            c_sz = m.group(1)
    parts = []
    if m_sz:
        parts.append(f"model={m_sz}")
    if kv_sz:
        parts.append(f"KV={kv_sz}")
    if c_sz:
        parts.append(f"comp={c_sz}")
    return ", ".join(parts) if parts else None


def run_stress_request(
    host: str,
    port: int,
    prompt: str,
    max_tokens: int,
    timeout_sec: float,
    session: ServerSession,
) -> Dict[str, Any]:
    url = f"http://{host}:{port}/v1/chat/completions"
    body: Dict[str, Any] = {
        "messages": [{"role": "user", "content": prompt}],
        "temperature": 0.0,
        "max_tokens": max_tokens,
        "stream": False,
        "cache_prompt": False,
    }

    log_offset = len(session.logs)
    req = urllib.request.Request(
        url,
        data=json.dumps(body).encode("utf-8"),
        headers={"Content-Type": "application/json", "User-Agent": "Snarta-CtxStress/1.0"},
        method="POST",
    )
    t0 = time.time()
    with urllib.request.urlopen(req, timeout=timeout_sec) as resp:
        raw = resp.read().decode("utf-8", errors="replace")
    total_sec = time.time() - t0
    data = json.loads(raw)

    timings = data.get("timings") or {}
    usage = data.get("usage") or {}
    choices = data.get("choices") or [{}]
    msg = choices[0].get("message") or {}
    content = (msg.get("content") or "") + "\n" + (msg.get("reasoning_content") or "")

    prompt_tokens = int(timings.get("prompt_n") or usage.get("prompt_tokens") or 0)
    completion_tokens = int(timings.get("predicted_n") or usage.get("completion_tokens") or 0)
    prefill_ms = float(timings.get("prompt_ms") or 0.0)
    eval_ms = float(timings.get("predicted_ms") or 0.0)
    prompt_tps = float(timings.get("prompt_per_second") or 0.0)
    eval_tps = float(timings.get("predicted_per_second") or 0.0)

    # Fallback to server logs if JSON timings were omitted
    if eval_tps <= 0.0 or prompt_tps <= 0.0:
        for line in session.logs[log_offset:]:
            pm = PROMPT_EVAL_RE.search(line)
            if pm and prompt_tps <= 0.0:
                prefill_ms = float(pm.group(1))
                prompt_tokens = prompt_tokens or int(pm.group(2))
                prompt_tps = float(pm.group(3))
            em = EVAL_TIME_RE.search(line)
            if em and eval_tps <= 0.0:
                eval_ms = float(em.group(1))
                completion_tokens = completion_tokens or int(em.group(2))
                eval_tps = float(em.group(3))

    return {
        "content": content,
        "prompt_tokens": prompt_tokens,
        "completion_tokens": completion_tokens,
        "prefill_ms": prefill_ms,
        "eval_ms": eval_ms,
        "prompt_eval_tps": prompt_tps,
        "eval_tps": eval_tps,
        "total_sec": total_sec,
    }


def build_server_cmd(
    server_path: Path,
    model_path: Path,
    host: str,
    port: int,
    ctx_size: int,
    args: argparse.Namespace,
    mtp_path: Optional[Path],
    reasoning_cli_args: List[str],
) -> List[str]:
    cmd = [
        str(server_path),
        "-m",
        str(model_path),
        "--host",
        host,
        "--port",
        str(port),
        "-c",
        str(ctx_size),
        "-ngl",
        str(args.ngl),
        "-b",
        str(args.batch_size),
        "-ub",
        str(args.ubatch_size),
        "--no-webui",
    ]
    cmd.extend(reasoning_cli_args)
    if args.ncmoe is not None and str(args.ncmoe).lower() != "none":
        cmd.extend(["-ncmoe", str(args.ncmoe)])
    if args.kv_type and args.kv_type.lower() != "f16":
        cmd.extend(["-ctk", args.kv_type, "-ctv", args.kv_type])
    if args.fa and args.fa.lower() != "off":
        cmd.extend(["-fa", args.fa])
    if args.load_mode == "no-mmap":
        cmd.append("--no-mmap")
    elif args.load_mode == "mlock":
        cmd.append("--mlock")
    if mtp_path is not None:
        cmd.extend(["-md", str(mtp_path), "--spec-type", "draft-mtp"])
    if args.extra_args:
        cmd.extend(args.extra_args.split())
    return cmd


def print_summary_table(results: List[CtxStressResult]) -> None:
    print("\n" + "=" * 108)
    print(
        f"{'Ctx':>8} | {'Status':<8} | {'Prompt':>8} | {'Load(s)':>7} | "
        f"{'PP tok/s':>9} | {'Prefill':>8} | {'TG tok/s':>9} | {'Needle':<6} | {'KV / Note'}"
    )
    print("-" * 108)
    for r in results:
        prefill_s = f"{r.prefill_ms / 1000.0:.1f}s" if r.prefill_ms > 0 else "-"
        pp_s = f"{r.prompt_eval_tps:.1f}" if r.prompt_eval_tps > 0 else "-"
        tg_s = f"{r.eval_tps:.2f}" if r.eval_tps > 0 else "-"
        needle_s = "PASS" if r.needle_ok else ("-" if r.status != "OK" else "FAIL")
        note = r.kv_memory_hint or ""
        if r.error_message:
            short_err = r.error_message.splitlines()[0][:36]
            note = f"{note} {short_err}".strip()
        print(
            f"{r.ctx_size:>8} | {r.status:<8} | {r.actual_prompt_tokens:>8} | "
            f"{r.load_time_sec:>7.1f} | {pp_s:>9} | {prefill_s:>8} | {tg_s:>9} | {needle_s:<6} | {note}"
        )
    print("=" * 108)

    ok_runs = [r for r in results if r.status == "OK"]
    if ok_runs:
        max_ok = max(ok_runs, key=lambda r: r.ctx_size)
        recalled = [r for r in ok_runs if r.needle_ok]
        max_recall = max(recalled, key=lambda r: r.ctx_size) if recalled else None
        print(f"Max stable context (load + full prefill + decode): {max_ok.ctx_size} tokens ({max_ok.eval_tps:.2f} tok/s)")
        if max_recall:
            print(f"Max verified recall context (needle PASS):         {max_recall.ctx_size} tokens ({max_recall.eval_tps:.2f} tok/s)")
    else:
        print("No context size succeeded. Check VRAM/RAM availability, -ncmoe, or --kv-type.")


def save_reports(
    out_dir: Path,
    model_path: Path,
    args: argparse.Namespace,
    results: List[CtxStressResult],
) -> Tuple[Path, Path]:
    out_dir.mkdir(parents=True, exist_ok=True)
    ts = datetime.now().strftime("%Y%m%d_%H%M%S")
    safe_name = re.sub(r"[^A-Za-z0-9_.-]+", "_", model_path.stem)
    json_path = out_dir / f"ctx_stress_{safe_name}_{ts}.json"
    md_path = out_dir / f"ctx_stress_{safe_name}_{ts}.md"

    payload = {
        "timestamp": ts,
        "model": model_path.name,
        "ncmoe": args.ncmoe,
        "kv_type": args.kv_type,
        "fa": args.fa,
        "fill_ratio": args.fill_ratio,
        "reasoning": args.reasoning,
        "reasoning_effort": args.reasoning_effort,
        "results": [asdict(r) for r in results],
    }
    json_path.write_text(json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8")

    lines = [
        f"# Context Stress Report: `{model_path.name}`",
        "",
        f"- **Date:** {ts}",
        f"- **Settings:** `-ncmoe {args.ncmoe}`, `--kv-type {args.kv_type}`, `-fa {args.fa}`, "
        f"`fill_ratio={args.fill_ratio:.0%}`, `reasoning={args.reasoning}/{args.reasoning_effort}`",
        "",
        "| Context | Status | Prompt tokens | Load (s) | PP tok/s | Prefill (s) | TG tok/s | Needle | KV / Note |",
        "|---:|---|---:|---:|---:|---:|---:|---|---|",
    ]
    for r in results:
        note = (r.kv_memory_hint or "") + (f" {r.error_message.splitlines()[0][:60]}" if r.error_message else "")
        needle = "PASS" if r.needle_ok else ("-" if r.status != "OK" else "FAIL")
        lines.append(
            f"| {r.ctx_size} | {r.status} | {r.actual_prompt_tokens} | {r.load_time_sec:.1f} | "
            f"{r.prompt_eval_tps:.1f} | {r.prefill_ms / 1000.0:.1f} | {r.eval_tps:.2f} | {needle} | {note.strip()} |"
        )
    md_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    return md_path, json_path


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Snarta Context Stress Benchmark: find maximum stable context (-c) and full-KV speed."
    )
    parser.add_argument("-s", "--server", type=Path, help="Path to llama-server binary.")
    parser.add_argument("-m", "--model", type=Path, help="Path to GGUF model.")
    parser.add_argument(
        "--contexts",
        type=str,
        default=",".join(str(c) for c in DEFAULT_CONTEXTS),
        help="Comma-separated context sizes to test (e.g. '32k,48k,64k,96k,128k').",
    )
    parser.add_argument(
        "--fill-ratio",
        type=float,
        default=0.85,
        help="Fraction of -c to fill with calibrated prompt tokens (default: 0.85).",
    )
    parser.add_argument("--ncmoe", type=str, default=None, help="Value for -ncmoe (e.g. 18 or none).")
    parser.add_argument("-ngl", type=int, default=999, help="GPU offload layers (default: 999).")
    parser.add_argument("-b", "--batch-size", type=int, default=2048, help="Logical batch size (default: 2048).")
    parser.add_argument("-ub", "--ubatch-size", type=int, default=512, help="Physical ubatch size (default: 512).")
    parser.add_argument("--kv-type", type=str, default="q8_0", help="KV cache type for -ctk/-ctv (default: q8_0).")
    parser.add_argument("--fa", type=str, default="on", help="Flash attention mode (default: on).")
    parser.add_argument(
        "--load-mode",
        choices=["mmap", "no-mmap", "mlock"],
        default="mmap",
        help="Model memory mapping mode (default: mmap).",
    )
    parser.add_argument("--mtp", type=str, default="none", help="MTP draft layer path, 'auto', or 'none'.")
    parser.add_argument(
        "--reasoning",
        choices=["off", "on", "auto"],
        default="off",
        help="Reasoning mode during stress test (default: off for fast needle verification).",
    )
    parser.add_argument(
        "--reasoning-effort",
        choices=["auto", "low", "medium", "high", "xhigh"],
        default="auto",
        help="Reasoning effort level when reasoning is enabled.",
    )
    parser.add_argument("--max-tokens", type=int, default=128, help="Max completion tokens (default: 128).")
    parser.add_argument("--host", type=str, default="127.0.0.1", help="Bind host (default: 127.0.0.1).")
    parser.add_argument("--port", type=int, default=8091, help="Bind port (default: 8091).")
    parser.add_argument("--startup-timeout", type=float, default=180.0, help="Server load timeout in seconds.")
    parser.add_argument("--req-timeout", type=float, default=600.0, help="Per-request prefill+eval timeout in seconds.")
    parser.add_argument("--cooldown", type=float, default=4.0, help="Seconds to wait between context steps.")
    parser.add_argument(
        "--load-only",
        action="store_true",
        help="Only load the model and measure VRAM/KV buffer sizes (skip prefill/decode).",
    )
    parser.add_argument(
        "--max-shared-mb",
        type=int,
        default=400,
        help="Shared GPU memory threshold (MB) above which Windows VRAM spill is flagged (default: 400).",
    )
    parser.add_argument(
        "--no-stop-on-fail",
        action="store_true",
        help="Continue testing larger contexts even after an OOM/load failure.",
    )
    parser.add_argument("--extra-args", type=str, default="", help="Additional raw llama-server CLI flags.")
    parser.add_argument("-o", "--output-dir", type=Path, default=BENCH_DIR / "reports", help="Output directory.")
    parser.add_argument("-v", "--verbose", action="store_true", help="Stream llama-server logs live.")

    args = parser.parse_args()

    server_path = args.server or find_llama_server()
    model_path = args.model or find_default_model()
    if not server_path or not server_path.is_file():
        print("Error: llama-server not found. Pass -s <path>.", file=sys.stderr)
        return 1
    if not model_path or not model_path.is_file():
        print("Error: GGUF model not found. Pass -m <path>.", file=sys.stderr)
        return 1

    contexts = parse_context_list(args.contexts)
    mtp_path: Optional[Path] = None
    if args.mtp and args.mtp.lower() != "none":
        if args.mtp.lower() == "auto":
            mtp_path = find_matching_mtp_layer(model_path)
        else:
            p = Path(args.mtp)
            if p.is_file():
                mtp_path = p

    reasoning_cli_args, effective_effort, reasoning_notice = resolve_reasoning_args(
        reasoning_mode=args.reasoning,
        requested_effort=args.reasoning_effort,
        model_path=model_path,
    )

    print(f"Model:    {model_path.name}")
    print(f"Server:   {server_path}")
    print(f"Contexts: {', '.join(str(c) for c in contexts)} (fill={args.fill_ratio:.0%}, kv={args.kv_type}, ncmoe={args.ncmoe})")
    print(f"Reason:   mode={args.reasoning}, effort={effective_effort or 'default'}" + (f" ({reasoning_notice})" if reasoning_notice else ""))

    results: List[CtxStressResult] = []
    for idx, ctx in enumerate(contexts):
        needle_code = f"SNARTA-{ctx // 1024}K-{7319 + idx * 113}"
        target_fill = max(1024, min(ctx - args.max_tokens - 256, int(ctx * args.fill_ratio)))
        res = CtxStressResult(
            ctx_size=ctx,
            target_fill_tokens=target_fill,
            needle_code=needle_code,
        )
        print(f"\n[{idx + 1}/{len(contexts)}] Testing -c {ctx} (target prompt ~{target_fill} tokens)...", flush=True)

        wait_for_port_release(args.host, args.port, timeout_sec=10.0)
        cmd = build_server_cmd(
            server_path, model_path, args.host, args.port, ctx, args, mtp_path, reasoning_cli_args
        )
        session = ServerSession(cmd, args.host, args.port, verbose=args.verbose)

        try:
            res.load_time_sec = session.start(startup_timeout=args.startup_timeout)
            res.kv_memory_hint = extract_kv_memory_hint(session.logs)
            ded_mb, sh_mb = read_windows_gpu_memory_mb()
            res.dedicated_vram_mb = ded_mb
            res.shared_vram_mb = sh_mb
            vram_info = f", VRAM={ded_mb}MB ded / {sh_mb}MB shared" if ded_mb > 0 else ""
            print(f"  Loaded in {res.load_time_sec:.1f}s ({res.kv_memory_hint or 'KV size n/a'}{vram_info})", flush=True)

            if args.load_only:
                if sh_mb > args.max_shared_mb:
                    res.status = "SPILL"
                    res.error_message = f"VRAM spill to shared RAM ({sh_mb} MB)"
                else:
                    res.status = "OK"
            else:
                prompt, est_tokens = build_calibrated_haystack(args.host, args.port, target_fill, needle_code)
                print(f"  Sending {est_tokens} prompt tokens (needle={needle_code})...", flush=True)

                out = run_stress_request(
                    host=args.host,
                    port=args.port,
                    prompt=prompt,
                    max_tokens=args.max_tokens,
                    timeout_sec=args.req_timeout,
                    session=session,
                )
                ded2, sh2 = read_windows_gpu_memory_mb()
                if ded2 > 0:
                    res.dedicated_vram_mb = max(res.dedicated_vram_mb, ded2)
                    res.shared_vram_mb = max(res.shared_vram_mb, sh2)
                res.actual_prompt_tokens = out["prompt_tokens"] or est_tokens
                res.completion_tokens = out["completion_tokens"]
                res.prefill_ms = out["prefill_ms"]
                res.eval_ms = out["eval_ms"]
                res.prompt_eval_tps = out["prompt_eval_tps"]
                res.eval_tps = out["eval_tps"]
                res.total_sec = out["total_sec"]
                res.needle_ok = needle_code in out["content"]
                res.status = "SPILL" if res.shared_vram_mb > args.max_shared_mb else "OK"
                print(
                    f"  {res.status}: pp={res.prompt_eval_tps:.1f} tok/s ({res.prefill_ms / 1000.0:.1f}s), "
                    f"tg={res.eval_tps:.2f} tok/s, needle={'PASS' if res.needle_ok else 'FAIL'}, "
                    f"VRAM={res.dedicated_vram_mb}MB/{res.shared_vram_mb}MB shared",
                    flush=True,
                )
        except urllib.error.HTTPError as e:
            err_body = e.read().decode("utf-8", errors="replace")[:300]
            res.status = classify_error(err_body, session.logs)
            res.error_message = f"HTTP {e.code}: {err_body}"
            print(f"  FAILED ({res.status}): {res.error_message}", flush=True)
        except Exception as e:
            res.status = classify_error(str(e), session.logs)
            res.error_message = str(e)
            print(f"  FAILED ({res.status}): {res.error_message.splitlines()[0]}", flush=True)
        finally:
            session.stop()

        results.append(res)
        if res.status != "OK" and not args.no_stop_on_fail:
            print("  Stopping sweep after failure (use --no-stop-on-fail to continue).", flush=True)
            break
        if idx + 1 < len(contexts) and args.cooldown > 0:
            time.sleep(args.cooldown)

    print_summary_table(results)
    md_path, json_path = save_reports(args.output_dir, model_path, args, results)
    print(f"\nReports saved:\n  - {md_path}\n  - {json_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
