use crate::config::{ModelSettings, ServerConfig};
use crate::gguf::GgufMeta;
use std::path::Path;

pub fn build_server_args(
    model_path: &Path,
    server: &ServerConfig,
    settings: &ModelSettings,
    meta: Option<&GgufMeta>,
    ctx_override: Option<u32>,
    prompt_cache_path: Option<&Path>,
) -> Vec<String> {
    let ctx = ctx_override.unwrap_or(settings.ctx);
    let mut args = vec![
        "-m".to_string(),
        model_path.to_string_lossy().into_owned(),
        "--host".to_string(),
        server.host.clone(),
        "--port".to_string(),
        server.port.to_string(),
        "--no-webui".to_string(),
        "--jinja".to_string(),
        "-fit".to_string(),
        "off".to_string(),
        "--reasoning-format".to_string(),
        "auto".to_string(),
    ];

    let effective_effort = crate::gguf::resolve_reasoning_effort(
        &settings.reasoning_effort,
        meta.and_then(|m| m.supported_reasoning_efforts.as_deref()),
    );
    if effective_effort == "off" {
        args.push("--reasoning".to_string());
        args.push("off".to_string());
    } else {
        args.push("--reasoning".to_string());
        args.push("on".to_string());
        args.push("--reasoning-effort".to_string());
        args.push(effective_effort);
    }

    if settings.reasoning_preserve {
        args.push("--reasoning-preserve".to_string());
    }

    args.extend([
        "-c".to_string(),
        ctx.to_string(),
        "-ngl".to_string(),
        settings.ngl.to_string(),
        "-b".to_string(),
        settings.batch.to_string(),
        "-ub".to_string(),
        settings.ubatch.to_string(),
        "-fa".to_string(),
        if settings.flash_attn { "on" } else { "off" }.to_string(),
    ]);

    if settings.mlock {
        args.push("--load-mode".to_string());
        args.push("mlock".to_string());
    } else if !settings.mmap {
        args.push("--load-mode".to_string());
        args.push("none".to_string());
    }

    args.extend([
        "-np".to_string(),
        "1".to_string(),
        "-ctk".to_string(),
        settings.kv_type.clone(),
        "-ctv".to_string(),
        settings.kv_type.clone(),
    ]);

    if settings.prompt_cache
        && let Some(cache_file) = prompt_cache_path
    {
        args.push("--prompt-cache".to_string());
        args.push(cache_file.to_string_lossy().into_owned());
    }

    let mmproj_file = match settings.mmproj.as_deref().map(str::trim) {
        None | Some("") | Some("none") | Some("off") | Some("false") => None,
        Some("auto") => find_matching_mmproj(model_path),
        Some("on") | Some("true") => find_matching_mmproj(model_path).or_else(|| {
            let parent = model_path.parent()?;
            list_matching_aux_gguf(parent, "mmproj")
                .into_iter()
                .next()
                .map(|name| parent.join(name))
        }),
        Some(mm) => {
            let p = Path::new(mm);
            if p.is_absolute() {
                Some(p.to_path_buf())
            } else if let Some(parent) = model_path.parent() {
                Some(parent.join(p))
            } else {
                Some(p.to_path_buf())
            }
        }
    };
    if let Some(mm_path) = mmproj_file {
        args.push("--mmproj".to_string());
        args.push(mm_path.to_string_lossy().into_owned());
    }

    // Speculative decoding for MTP models (companion mtp-*.gguf or built-in nextn predict layers)
    let mtp_mode = settings.mtp.as_deref().map(str::trim);
    let mtp_disabled = matches!(mtp_mode, Some("none") | Some("off") | Some("false"));
    let mtp_forced_on = matches!(mtp_mode, Some("on") | Some("true"));
    let mtp_file = match mtp_mode {
        Some("none") | Some("off") | Some("false") => None,
        Some("auto") | Some("on") | Some("true") | None | Some("") => {
            find_matching_mtp_layer(model_path)
        }
        Some(custom) => {
            let p = Path::new(custom);
            if p.is_absolute() {
                Some(p.to_path_buf())
            } else if let Some(parent) = model_path.parent() {
                Some(parent.join(p))
            } else {
                Some(p.to_path_buf())
            }
        }
    };

    if let Some(mtp_path) = mtp_file {
        args.push("-md".to_string());
        args.push(mtp_path.to_string_lossy().into_owned());
        if !settings.extra_args.contains("--spec-type") {
            args.push("--spec-type".to_string());
            args.push("draft-mtp".to_string());
        }
    } else if !mtp_disabled
        && (mtp_forced_on || meta.is_some_and(GgufMeta::has_mtp))
        && !settings.extra_args.contains("--spec-")
    {
        args.push("--spec-type".to_string());
        args.push("draft-mtp".to_string());
    }

    if let Some(raw_lora) = settings.lora.as_deref().map(str::trim)
        && !raw_lora.is_empty()
        && !matches!(raw_lora, "none" | "off" | "false")
    {
        let mut plain_loras = Vec::new();
        let mut scaled_loras = Vec::new();
        for entry in raw_lora.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (file_part, scale_part) = split_lora_scale(entry);
            let p = Path::new(file_part);
            let resolved = if p.is_absolute() {
                p.to_path_buf()
            } else if let Some(parent) = model_path.parent() {
                parent.join(p)
            } else {
                p.to_path_buf()
            };
            let resolved_str = resolved.to_string_lossy().into_owned();
            if let Some(scale) = scale_part {
                scaled_loras.push(format!("{resolved_str}:{scale}"));
            } else {
                plain_loras.push(resolved_str);
            }
        }
        if !plain_loras.is_empty() {
            args.push("--lora".to_string());
            args.push(plain_loras.join(","));
        }
        if !scaled_loras.is_empty() {
            args.push("--lora-scaled".to_string());
            args.push(scaled_loras.join(","));
        }
    }

    // Auto-detect optimal -ncmoe for MoE models (e.g. Gemma 4 A4B) if not overridden
    if !settings.extra_args.contains("-ncmoe") {
        let model_fname = model_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        if let Some(nc) = detect_optimal_ncmoe_from_name(model_fname) {
            args.push("-ncmoe".to_string());
            args.push(nc.to_string());
        }
    }

    const BLOCKED_EXTRA_FLAGS: &[&str] = &[
        "--host",
        "--port",
        "--api-key",
        "--api-key-file",
        "--webui",
        "--no-webui",
        "--ssl-key-file",
        "--ssl-cert-file",
    ];

    let mut extra_iter = settings.extra_args.split_whitespace().peekable();
    while let Some(extra) = extra_iter.next() {
        let flag_name = extra.split('=').next().unwrap_or(extra);
        if BLOCKED_EXTRA_FLAGS.contains(&flag_name) {
            if !extra.contains('=')
                && extra_iter.peek().is_some_and(|next| !next.starts_with('-'))
            {
                extra_iter.next();
            }
            continue;
        }

        if extra == "--no-mmap" {
            if let Some(pos) = args.iter().position(|a| a == "--load-mode") {
                args.remove(pos);
                if pos < args.len() && !args[pos].starts_with('-') {
                    args.remove(pos);
                }
            }
            args.push("--load-mode".to_string());
            args.push("none".to_string());
            continue;
        }

        if extra.starts_with('-')
            && let Some(pos) = args.iter().position(|a| a == flag_name)
        {
            args.remove(pos);
            if pos < args.len() && !args[pos].starts_with('-') {
                args.remove(pos);
            }
        }
        args.push(extra.to_string());
    }

    args
}

pub fn quote_arg(s: &str) -> String {
    if s.is_empty() {
        return "\"\"".to_string();
    }
    if s.contains(' ') || s.contains('\t') || s.contains('"') {
        format!("\"{}\"", s.replace('"', "\\\""))
    } else {
        s.to_string()
    }
}

pub fn list_matching_aux_gguf(models_dir: &Path, keyword: &str) -> Vec<String> {
    let kw = keyword.to_ascii_lowercase();
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(models_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Some(ext) = path.extension()
                && ext.eq_ignore_ascii_case("gguf")
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
                && name.to_ascii_lowercase().contains(&kw)
            {
                files.push(name.to_string());
            }
        }
    }
    files.sort();
    files
}

pub fn list_lora_gguf(models_dir: &Path) -> Vec<String> {
    let mut files = Vec::new();
    if let Ok(entries) = std::fs::read_dir(models_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Some(ext) = path.extension()
                && ext.eq_ignore_ascii_case("gguf")
                && crate::gguf::is_lora_gguf(&path)
                && let Some(name) = path.file_name().and_then(|n| n.to_str())
            {
                files.push(name.to_string());
            }
        }
    }
    files.sort();
    files
}

fn split_lora_scale(entry: &str) -> (&str, Option<&str>) {
    if let Some((path_part, scale_part)) = entry.rsplit_once(':') {
        let scale_trimmed = scale_part.trim();
        if !path_part.is_empty()
            && !scale_trimmed.is_empty()
            && !scale_trimmed.contains('/')
            && !scale_trimmed.contains('\\')
            && scale_trimmed.parse::<f32>().is_ok()
        {
            return (path_part.trim(), Some(scale_trimmed));
        }
    }
    (entry, None)
}

pub fn find_matching_mmproj(model_path: &Path) -> Option<std::path::PathBuf> {
    let parent = model_path.parent()?;
    let model_name = model_path
        .file_name()?
        .to_string_lossy()
        .to_ascii_lowercase();
    let is_gemma4 = model_name.contains("gemma-4") || model_name.contains("gemma4");

    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Some(ext) = path.extension()
                && ext.eq_ignore_ascii_case("gguf")
            {
                let fname = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase();
                if fname.contains("mmproj") {
                    let matched = (is_gemma4
                        && (fname.contains("gemma-4") || fname.contains("gemma4")))
                        || (!is_gemma4 && !fname.contains("gemma"));
                    if matched {
                        return Some(path);
                    }
                }
            }
        }
    }
    None
}

pub fn find_matching_mtp_layer(model_path: &Path) -> Option<std::path::PathBuf> {
    let parent = model_path.parent()?;
    let model_name = model_path
        .file_name()?
        .to_string_lossy()
        .to_ascii_lowercase();
    let is_gemma4 = model_name.contains("gemma-4") || model_name.contains("gemma4");

    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Some(ext) = path.extension()
                    && ext.eq_ignore_ascii_case("gguf") {
                        let fname = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_ascii_lowercase();
                        if fname.contains("mtp") {
                            let matched = (is_gemma4
                                && (fname.contains("gemma-4")
                                    || fname.contains("gemma4")
                                    || fname.starts_with("mtp-")))
                                || (!is_gemma4 && !fname.contains("gemma"));
                            if matched {
                                return Some(path);
                            }
                        }
                    }
        }
    }
    None
}

pub fn detect_optimal_ncmoe_from_name(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let is_moe = lower.contains("moe")
        || lower.contains("a4b")
        || lower.contains("gemma-4")
        || lower.contains("gemma4")
        || lower.contains("mixtral")
        || lower.contains("dbrx");
    if !is_moe {
        return None;
    }
    if lower.contains("-q8") || lower.contains("_q8") || lower.contains(".q8") {
        Some(17)
    } else if lower.contains("-q6") || lower.contains("_q6") || lower.contains(".q6") {
        Some(14)
    } else if lower.contains("-q5") || lower.contains("_q5") || lower.contains(".q5") {
        Some(10)
    } else if lower.contains("-q4")
        || lower.contains("_q4")
        || lower.contains(".q4")
        || lower.contains("-q3")
        || lower.contains("_q3")
        || lower.contains(".q3")
    {
        Some(6)
    } else {
        None
    }
}

pub fn format_cmd(exe: &Path, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(quote_arg(&exe.to_string_lossy()));
    for a in args {
        parts.push(quote_arg(a));
    }
    parts.join(" ")
}

pub fn format_launch_params(s: &ModelSettings, ctx: u32) -> String {
    let mut parts = vec![
        format!("ctx={ctx}"),
        format!("ngl={}", s.ngl),
        format!("batch={}", s.batch),
        format!("ubatch={}", s.ubatch),
        format!("kv_type={}", s.kv_type),
        format!("flash_attn={}", s.flash_attn),
        format!("mlock={}", s.mlock),
        format!("mmap={}", s.mmap),
        format!("prompt_cache={}", s.prompt_cache),
        format!("reasoning_effort={}", s.reasoning_effort),
        format!("reasoning_preserve={}", s.reasoning_preserve),
    ];
    if let Some(ref mm) = s.mmproj {
        parts.push(format!("mmproj=\"{mm}\""));
    }
    if let Some(ref mtp) = s.mtp {
        parts.push(format!("mtp=\"{mtp}\""));
    }
    if let Some(ref lora) = s.lora {
        parts.push(format!("lora=\"{lora}\""));
    }
    if !s.extra_args.trim().is_empty() {
        parts.push(format!("extra_args=\"{}\"", s.extra_args.trim()));
    }
    parts.join(" ")
}

pub fn launch_params_changed(a: &ModelSettings, b: &ModelSettings) -> bool {
    a.ctx != b.ctx
        || a.ngl != b.ngl
        || a.batch != b.batch
        || a.ubatch != b.ubatch
        || a.kv_type != b.kv_type
        || a.flash_attn != b.flash_attn
        || a.mlock != b.mlock
        || a.mmap != b.mmap
        || a.prompt_cache != b.prompt_cache
        || a.reasoning_effort != b.reasoning_effort
        || a.reasoning_preserve != b.reasoning_preserve
        || a.mmproj != b.mmproj
        || a.mtp != b.mtp
        || a.lora != b.lora
        || a.extra_args != b.extra_args
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn builds_known_good_command_line() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            reasoning_preserve: true,
            ..Default::default()
        };
        let args = build_server_args(
            Path::new("models/Qwen3.8.gguf"),
            &srv,
            &settings,
            None,
            Some(32768),
            None,
        );
        assert!(args.contains(&"--jinja".to_string()));
        assert!(args.contains(&"--reasoning-preserve".to_string()));
        assert!(
            args.windows(2)
                .any(|w| w == ["--reasoning-effort", "medium"])
        );
        assert!(args.windows(2).any(|w| w == ["--load-mode", "mlock"]));
        assert!(args.windows(2).any(|w| w == ["-ctk", "q8_0"]));
        assert!(args.windows(2).any(|w| w == ["-c", "32768"]));
    }

    #[test]
    fn adds_spec_type_mtp_when_model_has_nextn_layers() {
        let srv = ServerConfig::default();
        let settings = ModelSettings::default();
        let meta = GgufMeta {
            file_name: "m.gguf".to_string(),
            path: PathBuf::from("m.gguf"),
            total_size_bytes: 1000,
            quant_label: "IQ3_M".to_string(),
            architecture: "qwen3next".to_string(),
            block_count: 64,
            kv_layer_count: 16,
            head_count_kv: 8,
            head_dim: 128,
            context_length: 32768,
            nextn_predict_layers: 1,
            supports_reasoning: true,
            supports_enable_thinking: true,
            reasoning_mode: crate::gguf::ReasoningMode::Toggleable,
            supported_reasoning_efforts: None,
        };
        let args = build_server_args(
            Path::new("m.gguf"),
            &srv,
            &settings,
            Some(&meta),
            None,
            None,
        );
        assert!(args.windows(2).any(|w| w == ["--spec-type", "draft-mtp"]));
    }

    #[test]
    fn formats_cmd_with_quotes() {
        let exe = Path::new("C:\\Program Files\\Snarta\\llama-server.exe");
        let args = vec![
            "-m".to_string(),
            "C:\\models\\test model.gguf".to_string(),
            "-c".to_string(),
            "32768".to_string(),
        ];
        let cmd = format_cmd(exe, &args);
        assert_eq!(
            cmd,
            "\"C:\\Program Files\\Snarta\\llama-server.exe\" -m \"C:\\models\\test model.gguf\" -c 32768"
        );
    }

    #[test]
    fn formats_launch_params_summary() {
        let s = ModelSettings::default();
        let summary = format_launch_params(&s, 65536);
        assert!(summary.contains("ctx=65536"));
        assert!(summary.contains("ngl=99"));
        assert!(summary.contains("batch=2048"));
        assert!(summary.contains("kv_type=q8_0"));
    }

    #[test]
    fn applies_custom_context_and_extra_args() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            ctx: 65536,
            mmap: false,
            mlock: false,
            extra_args: "-ncmoe 35".to_string(),
            ..Default::default()
        };
        let args = build_server_args(
            Path::new("models/gemma.gguf"),
            &srv,
            &settings,
            None,
            None,
            None,
        );
        assert!(args.windows(2).any(|w| w == ["-c", "65536"]));
        assert!(args.windows(2).any(|w| w == ["-ncmoe", "35"]));
        assert!(args.windows(2).any(|w| w == ["--load-mode", "none"]));
    }

    #[test]
    fn extra_args_overrides_defaults() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            extra_args: "--reasoning-format deepseek -c 16384".to_string(),
            ..Default::default()
        };
        let args = build_server_args(
            Path::new("models/gemma.gguf"),
            &srv,
            &settings,
            None,
            None,
            None,
        );
        assert!(args.windows(2).any(|w| w == ["--reasoning-format", "deepseek"]));
        assert!(!args.contains(&"auto".to_string()));
        assert!(args.windows(2).any(|w| w == ["-c", "16384"]));
    }

    #[test]
    fn handles_legacy_no_mmap_in_extra_args() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            extra_args: "-ncmoe 16 --no-mmap".to_string(),
            ..Default::default()
        };
        let args = build_server_args(
            Path::new("models/gemma.gguf"),
            &srv,
            &settings,
            None,
            None,
            None,
        );
        assert!(args.windows(2).any(|w| w == ["-ncmoe", "16"]));
        assert!(args.windows(2).any(|w| w == ["--load-mode", "none"]));
        assert!(!args.contains(&"--no-mmap".to_string()));
    }

    #[test]
    fn auto_detects_ncmoe_for_gemma4_moe() {
        let srv = ServerConfig::default();
        let settings = ModelSettings::default();
        let args = build_server_args(
            Path::new("models/gemma-4-26B-A4B-it-ultra-uncensored-heretic-Q4_K_M.gguf"),
            &srv,
            &settings,
            None,
            None,
            None,
        );
        assert!(args.windows(2).any(|w| w == ["-ncmoe", "6"]));
    }

    #[test]
    fn disables_spec_type_mtp_when_explicitly_none() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            mtp: Some("none".to_string()),
            ..Default::default()
        };
        let meta = GgufMeta {
            file_name: "Qwen4-35B-A3B.gguf".to_string(),
            path: PathBuf::from("Qwen4-35B-A3B.gguf"),
            total_size_bytes: 1000,
            quant_label: "Q4_K_M".to_string(),
            architecture: "qwen4exp".to_string(),
            block_count: 41,
            kv_layer_count: 10,
            head_count_kv: 2,
            head_dim: 256,
            context_length: 1048576,
            nextn_predict_layers: 1,
            supports_reasoning: true,
            supports_enable_thinking: true,
            reasoning_mode: crate::gguf::ReasoningMode::Toggleable,
            supported_reasoning_efforts: None,
        };
        let args = build_server_args(
            Path::new("Qwen4-35B-A3B.gguf"),
            &srv,
            &settings,
            Some(&meta),
            None,
            None,
        );
        assert!(!args.contains(&"--spec-type".to_string()));
        assert!(!args.contains(&"draft-mtp".to_string()));
        assert!(!args.contains(&"-md".to_string()));
    }

    #[test]
    fn forces_spec_type_mtp_when_explicitly_on() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            mtp: Some("on".to_string()),
            ..Default::default()
        };
        let args = build_server_args(
            Path::new("models/m.gguf"),
            &srv,
            &settings,
            None,
            None,
            None,
        );
        assert!(args.windows(2).any(|w| w == ["--spec-type", "draft-mtp"]));
    }

    #[test]
    fn custom_mtp_draft_model_appended() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            mtp: Some("mtp-gemma-4-26B-A4B-it.gguf".to_string()),
            ..Default::default()
        };
        let args = build_server_args(
            Path::new("models/gemma-4-26B-A4B.gguf"),
            &srv,
            &settings,
            None,
            None,
            None,
        );
        assert!(args.contains(&"-md".to_string()));
        assert!(args.windows(2).any(|w| w == ["--spec-type", "draft-mtp"]));
    }

    #[test]
    fn includes_no_webui_and_blocks_security_flag_overrides() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            extra_args: "--host 0.0.0.0 --host=192.168.1.5 --port 9999 --api-key fake --api-key=evil --webui -ncmoe 12".to_string(),
            ..Default::default()
        };
        let args = build_server_args(
            Path::new("models/gemma.gguf"),
            &srv,
            &settings,
            None,
            None,
            None,
        );
        assert!(args.contains(&"--no-webui".to_string()));
        assert!(args.windows(2).any(|w| w == ["--host", "127.0.0.1"]));
        assert!(args.windows(2).any(|w| w == ["--port", "8089"]));
        assert!(args.windows(2).any(|w| w == ["-ncmoe", "12"]));
        for forbidden in ["0.0.0.0", "192.168.1.5", "9999", "--api-key", "fake", "evil", "--webui"] {
            assert!(
                !args.iter().any(|a| a.contains(forbidden)),
                "forbidden token leaked into args: {forbidden} -> {args:?}"
            );
        }
    }

    #[test]
    fn maps_unsupported_reasoning_effort_for_qwen4_template() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            reasoning_effort: "medium".to_string(),
            ..Default::default()
        };
        let meta = GgufMeta {
            file_name: "Qwen4-35B-A3B-Q4_K_M.gguf".to_string(),
            path: PathBuf::from("Qwen4-35B-A3B-Q4_K_M.gguf"),
            total_size_bytes: 1000,
            quant_label: "Q4_K_M".to_string(),
            architecture: "qwen4exp".to_string(),
            block_count: 41,
            kv_layer_count: 10,
            head_count_kv: 2,
            head_dim: 256,
            context_length: 1048576,
            nextn_predict_layers: 1,
            supports_reasoning: true,
            supports_enable_thinking: true,
            reasoning_mode: crate::gguf::ReasoningMode::Toggleable,
            supported_reasoning_efforts: Some(vec![
                "xhigh".to_string(),
                "high".to_string(),
                "low".to_string(),
                "off".to_string(),
            ]),
        };
        let args = build_server_args(
            Path::new("Qwen4-35B-A3B-Q4_K_M.gguf"),
            &srv,
            &settings,
            Some(&meta),
            None,
            None,
        );
        assert!(args.windows(2).any(|w| w == ["--reasoning", "on"]));
        assert!(args.windows(2).any(|w| w == ["--reasoning-effort", "high"]));
        assert!(!args.windows(2).any(|w| w == ["--reasoning-effort", "medium"]));
    }

    #[test]
    fn builds_lora_and_lora_scaled_args() {
        let srv = ServerConfig::default();
        let settings = ModelSettings {
            lora: Some("qwen4-35b-a3b-multilingual-fix.gguf".to_string()),
            ..Default::default()
        };
        let args = build_server_args(
            Path::new("models/Qwen4-35B-A3B-Q4_K_M.gguf"),
            &srv,
            &settings,
            None,
            None,
            None,
        );
        let expected = Path::new("models")
            .join("qwen4-35b-a3b-multilingual-fix.gguf")
            .to_string_lossy()
            .into_owned();
        assert!(args.windows(2).any(|w| w == ["--lora", expected.as_str()]));

        let scaled_settings = ModelSettings {
            lora: Some("a.gguf, b.gguf:0.8".to_string()),
            ..Default::default()
        };
        let scaled_args = build_server_args(
            Path::new("models/Qwen4-35B-A3B-Q4_K_M.gguf"),
            &srv,
            &scaled_settings,
            None,
            None,
            None,
        );
        let expected_a = Path::new("models")
            .join("a.gguf")
            .to_string_lossy()
            .into_owned();
        let expected_b = format!(
            "{}:0.8",
            Path::new("models").join("b.gguf").to_string_lossy()
        );
        assert!(
            scaled_args
                .windows(2)
                .any(|w| w == ["--lora", expected_a.as_str()])
        );
        assert!(
            scaled_args
                .windows(2)
                .any(|w| w == ["--lora-scaled", expected_b.as_str()])
        );
    }

    #[test]
    fn split_lora_scale_handles_windows_drive_letter() {
        assert_eq!(
            split_lora_scale(r"C:\models\fix.gguf"),
            (r"C:\models\fix.gguf", None)
        );
        assert_eq!(
            split_lora_scale(r"C:\models\fix.gguf:0.75"),
            (r"C:\models\fix.gguf", Some("0.75"))
        );
    }
}
