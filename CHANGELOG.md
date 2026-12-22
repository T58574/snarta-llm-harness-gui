# Changelog

All notable changes to Snarta (`snarta-llm-harness-gui`) are documented in this file.

## [1.0.1] - 2026-12-22

### Added
- **Telegram bot bridge**: long-polling bridge (`[telegram]` in `snarta.toml`) running on the headless agent runner with per-chat JSONL sessions (`life/sessions/telegram_<chat_id>.jsonl`), Markdown-to-HTML rendering, live message editing, tool status lines, image attachments, and `/start`, `/new`, `/cancel` commands.
- **Automatic proxy detection for Telegram**: supports optional `telegram.proxy_url`, standard `HTTPS_PROXY`/`ALL_PROXY` environment variables, and Windows WinINET system proxy settings (`HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings`) without extra dependencies.
- **Startup error reporting**: logs fatal startup failures to `snarta.log` and shows a native Windows error dialog instead of exiting silently.

### Fixed
- **Live `/cancel` and non-blocking busy guard**: stopped joining the worker thread inside the `getUpdates` loop so `/cancel` interrupts active generations and concurrent messages immediately get a busy notice.
- **UTF-8 / HTML safety in Telegram formatting**: fixed byte-offset vs char-count splitting in `split_message` (including Cyrillic text), escaped HTML in tool statuses and system notices, split final messages under `LIVE_FLUSH_LIMIT`, and edited the live message on completion instead of posting duplicates.
- **Bot API error handling & redaction**: parsed Telegram error envelopes with `http_status_as_error(false)`, added backoff and throttled logging on `getUpdates` failures, skipped duplicate sends on `message is not modified` / HTTP 429, prefixed downloaded files with `file_unique_id`, and redacted bot tokens and proxy credentials from logs/errors.
- **Dynamic turn config reload**: reloaded `snarta.toml`, persona, workspace `cwd`, and running `lock.model` metadata before each Telegram turn, and checked for an active `llama-server` before appending user turns.
- **Config parsing & save safety**: accepted both scalar and array TOML values for `telegram.allowed_chat_ids`, refreshed `last_config_mtime` when adding processes to `prepare.never_list`, and reloaded external config edits before persisting window bounds so manual `[telegram]` settings are not overwritten.

## [0.1.0] - 2026-12-22

### Added
- **GitHub Actions CI & Release pipeline**: automated Windows test suite, release build, NSIS installer (`Snarta_<ver>_x64-setup.exe`), zip bundle, `SHA256SUMS.txt`, and VirusTotal API v3 scan verification.
- **Custom Snarta application icon**: embedded into `snarta.exe` and the NSIS installer (`assets/icon.ico`, `assets/icon.png`).
- **NVIDIA CUDA GPU support**: detects NVIDIA GPUs via DXGI, fetches and ranks CUDA builds from `ggml-org/llama.cpp` alongside companion `cudart` DLL archives, verifies `ggml-cuda.dll` and `CUDA0` devices, and picks the highest-VRAM discrete GPU automatically.
- **RU / EN interface localization**: added compile-time `i18n` module and persisted `ui.language` setting with an instant switcher in Settings.
- **In-app auto-updater**: checks GitHub Releases on startup, downloads installers exclusively from trusted GitHub release URLs, verifies SHA-256 against `SHA256SUMS.txt` before launching, and provides a manual check button in Settings.

### Changed
- **Muse Glimmer 1.5 template compatibility**: parses Jinja `reasoning_effort_map` allow-lists, maps unsupported `off` to `low`, passes `reasoning_effort` inside `chat_template_kwargs` (including auto-titles with `max_tokens=256`), and preserves reasoning via the native `reasoning_content` JSON field.
- **Diagnostics modal**: now reports the active discrete GPU across AMD, NVIDIA, and Intel with supported backend hints instead of assuming AMD only.
- **Workspace card interaction**: clicking anywhere on the sidebar workspace card opens the native GPUI folder picker.

### Fixed
- Fixed empty chat auto-titles and ignored `reasoning_effort` settings on models without `enable_thinking`.
- Fixed GPU telemetry selecting integrated AMD GPUs over higher-VRAM NVIDIA discrete GPUs on hybrid systems.
- Fixed `rust` stack-overflow edge cases in GPUI async spawn closures and test macros.
