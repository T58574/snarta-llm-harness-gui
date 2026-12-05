"""Reasoning flag resolution and GGUF chat-template inspection for Snarta benchmarks."""

import re
import struct
from pathlib import Path
from typing import List, Optional, Tuple

_GGUF_TYPE_STRING = 8
_MAX_HEADER_SCAN_BYTES = 32 * 1024 * 1024
_MAX_TEMPLATE_LEN = 1024 * 1024

_EFFORT_CHECK_RE = re.compile(
    r"reasoning_effort\s+(?:not\s+)?in\s*[\(\[]\s*([^\)\]]+)[\)\]]"
)
_QUOTED_TOKEN_RE = re.compile(r"""['"]([^'"]+)['"]""")

_FALLBACK_ORDER = {
    "xhigh": ("xhigh", "high", "medium", "low", "minimal"),
    "high": ("high", "xhigh", "medium", "low", "minimal"),
    "medium": ("medium", "high", "low", "xhigh", "minimal"),
    "low": ("low", "minimal", "medium", "high", "xhigh"),
    "minimal": ("minimal", "low", "medium", "high", "xhigh"),
}


def read_gguf_chat_template(model_path: Optional[Path]) -> Optional[str]:
    """Reads `tokenizer.chat_template` from a GGUF file header if present."""
    if not model_path:
        return None
    p = Path(model_path)
    if not p.is_file():
        return None
    try:
        with p.open("rb") as f:
            magic = f.read(4)
            if magic != b"GGUF":
                return None
            f.seek(0)
            data = f.read(_MAX_HEADER_SCAN_BYTES)
    except OSError:
        return None

    key = b"tokenizer.chat_template"
    idx = data.find(key)
    while idx != -1:
        pos = idx + len(key)
        if pos + 12 <= len(data):
            vtype, vlen = struct.unpack_from("<IQ", data, pos)
            if vtype == _GGUF_TYPE_STRING and 0 < vlen <= _MAX_TEMPLATE_LEN:
                end = pos + 12 + vlen
                if end <= len(data):
                    return data[pos + 12 : end].decode("utf-8", errors="replace")
        idx = data.find(key, idx + 1)
    return None


def detect_supported_reasoning_efforts(
    chat_template: Optional[str],
) -> Optional[List[str]]:
    """Extracts an explicit allow-list of `reasoning_effort` values from a Jinja template."""
    if not chat_template:
        return None
    for match in _EFFORT_CHECK_RE.finditer(chat_template):
        tokens = [
            t.strip().lower()
            for t in _QUOTED_TOKEN_RE.findall(match.group(1))
            if t.strip()
        ]
        if tokens:
            return tokens
    return None


def resolve_reasoning_args(
    reasoning_mode: str,
    requested_effort: Optional[str],
    model_path: Optional[Path] = None,
    reasoning_format: str = "auto",
) -> Tuple[List[str], Optional[str], Optional[str]]:
    """Builds conflict-free llama-server reasoning CLI flags.

    Returns `(cli_args, effective_effort, notice)`.
    - When reasoning is `off`, omits `--reasoning-effort` so strict Jinja templates
      (such as Qwen4) never fail with conflicting settings or invalid `'none'` effort.
    - When reasoning is `on`/`auto`, omits `--reasoning-effort` if the requested effort
      is `auto`/`default`/`none`/empty, and otherwise maps unsupported values (e.g.
      `'medium'` on Qwen4) to the closest effort accepted by the model's chat template.
    """
    mode = (reasoning_mode or "off").strip().lower()
    effort = (requested_effort or "").strip().lower()
    fmt = (reasoning_format or "auto").strip()

    if mode not in ("on", "off", "auto"):
        mode = "off"

    if mode == "off":
        return ["--reasoning-format", fmt, "--reasoning", "off"], None, None

    if effort in ("", "none", "default", "auto", "off"):
        return ["--reasoning-format", fmt, "--reasoning", mode], None, None

    supported = detect_supported_reasoning_efforts(read_gguf_chat_template(model_path))
    notice: Optional[str] = None
    effective = effort

    if supported and effort not in supported:
        candidates = _FALLBACK_ORDER.get(
            effort, ("high", "medium", "low", "xhigh", "minimal")
        )
        chosen = next((c for c in candidates if c in supported), None)
        if chosen is None:
            chosen = next((v for v in supported if v != "off"), None)
        if chosen:
            effective = chosen
            notice = (
                f"Adjusted reasoning_effort '{effort}' -> '{effective}' "
                f"(model template supports: {', '.join(supported)})"
            )
        else:
            return (
                ["--reasoning-format", fmt, "--reasoning", mode],
                None,
                f"Omitted unsupported reasoning_effort '{effort}' "
                f"(model template supports: {', '.join(supported)})",
            )

    return (
        [
            "--reasoning-format",
            fmt,
            "--reasoning",
            mode,
            "--reasoning-effort",
            effective,
        ],
        effective,
        notice,
    )
