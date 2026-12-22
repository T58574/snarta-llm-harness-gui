# Changelog

All notable changes to Snarta (`snarta-llm-harness-gui`) are documented in this file.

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
