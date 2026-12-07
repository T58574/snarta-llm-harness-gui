pub mod fs;
pub mod plan;
pub mod registry;
pub mod search_local;
pub mod security;
pub mod shell;
pub mod web_scrape;
pub mod web_search;

pub use registry::{
    active_tool_definitions_json, execute_tool_call, format_tool_summary,
    sanitize_tool_arguments_for_server,
};

#[cfg(test)]
pub use plan::set_plan_mode;
#[cfg(test)]
pub use security::{is_dangerous_command, resolve_inside_life};
#[cfg(test)]
pub use shell::sanitize_shell_command;

use crate::config::{FirecrawlConfig, SearchConfig};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

#[derive(Debug, Default, Clone)]
pub struct ExternalServiceKeys {
    pub tavily: Option<String>,
    pub parallel: Option<String>,
    pub exa: Option<String>,
    pub firecrawl: Option<String>,
    pub search_provider: String,
    pub cascade_order: Vec<String>,
    pub parallel_mode: String,
    pub exa_mode: String,
    pub firecrawl_api_url: String,
    pub firecrawl_mode: String,
    pub firecrawl_monthly_credit_limit: u64,
}

fn external_service_keys() -> &'static Mutex<ExternalServiceKeys> {
    static KEYS: OnceLock<Mutex<ExternalServiceKeys>> = OnceLock::new();
    KEYS.get_or_init(|| {
        Mutex::new(ExternalServiceKeys {
            search_provider: "cascade".to_string(),
            cascade_order: vec![
                "tavily".to_string(),
                "parallel".to_string(),
                "exa".to_string(),
            ],
            parallel_mode: "fast".to_string(),
            exa_mode: "auto".to_string(),
            firecrawl_api_url: "https://api.firecrawl.dev".to_string(),
            firecrawl_mode: "auto".to_string(),
            firecrawl_monthly_credit_limit: 1000,
            ..Default::default()
        })
    })
}

pub fn sync_config_keys(search: &SearchConfig, firecrawl: &FirecrawlConfig) {
    let mut g = external_service_keys()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let non_empty = |s: &str| {
        let t = s.trim();
        (!t.is_empty()).then(|| t.to_string())
    };
    g.tavily = non_empty(&search.tavily_api_key);
    g.parallel = non_empty(&search.parallel_api_key);
    g.exa = non_empty(&search.exa_api_key);
    g.firecrawl = non_empty(&firecrawl.api_key);
    g.search_provider = search.provider.trim().to_string();
    g.cascade_order = if search.cascade_order.is_empty() {
        vec![
            "tavily".to_string(),
            "parallel".to_string(),
            "exa".to_string(),
        ]
    } else {
        search.cascade_order.clone()
    };
    g.parallel_mode = non_empty(&search.parallel_mode).unwrap_or_else(|| "fast".to_string());
    g.exa_mode = non_empty(&search.exa_mode).unwrap_or_else(|| "auto".to_string());
    g.firecrawl_api_url = non_empty(&firecrawl.api_url)
        .unwrap_or_else(|| "https://api.firecrawl.dev".to_string())
        .trim_end_matches('/')
        .to_string();
    g.firecrawl_mode = non_empty(&firecrawl.mode).unwrap_or_else(|| "auto".to_string());
    g.firecrawl_monthly_credit_limit = firecrawl.monthly_credit_limit;
}

pub fn get_external_service_settings() -> ExternalServiceKeys {
    external_service_keys()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn get_tavily_api_key() -> Option<String> {
    external_service_keys()
        .lock()
        .ok()
        .and_then(|k| k.tavily.clone())
        .or_else(|| std::env::var("TAVILY_API_KEY").ok())
}

pub fn get_parallel_api_key() -> Option<String> {
    external_service_keys()
        .lock()
        .ok()
        .and_then(|k| k.parallel.clone())
        .or_else(|| std::env::var("PARALLEL_API_KEY").ok())
}

pub fn get_exa_api_key() -> Option<String> {
    external_service_keys()
        .lock()
        .ok()
        .and_then(|k| k.exa.clone())
        .or_else(|| std::env::var("EXA_API_KEY").ok())
}

pub fn get_firecrawl_api_key() -> Option<String> {
    external_service_keys()
        .lock()
        .ok()
        .and_then(|k| k.firecrawl.clone())
        .or_else(|| std::env::var("FIRECRAWL_API_KEY").ok())
}

pub const MAX_IDENTICAL_TOOL_CALLS: usize = 3;
pub const MAX_CONSECUTIVE_TOOL_ERRORS: usize = 4;
pub const MAX_SAME_FILE_READS: usize = 5;

#[derive(Debug, Clone)]
pub struct ToolOutcome {
    pub output: String,
    pub mem_added: Option<String>,
    pub new_cwd: Option<PathBuf>,
    pub viewed_image: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub struct ToolLoopGuard {
    pub steps: u32,
    pub last_sig: Option<(String, String)>,
    pub repeat_count: usize,
    recent_sigs: Vec<(String, String)>,
    consecutive_err_tool: Option<String>,
    consecutive_err_count: usize,
    file_read_counts: std::collections::HashMap<String, usize>,
}

fn extract_normalized_path(args: &str) -> Option<(String, String)> {
    let val = serde_json::from_str::<serde_json::Value>(args).ok()?;
    let raw = val.get("path")?.as_str()?.trim();
    if raw.is_empty() {
        return None;
    }
    let norm = raw.replace('\\', "/").to_ascii_lowercase();
    Some((raw.to_string(), norm))
}

impl ToolLoopGuard {
    pub fn allow_call(&mut self, name: &str, args: &str, max_steps: u32) -> Result<(), String> {
        if max_steps > 0 && self.steps >= max_steps {
            return Err(format!("Tool step limit ({max_steps}) reached."));
        }
        if self.consecutive_err_tool.as_deref() == Some(name)
            && self.consecutive_err_count >= MAX_CONSECUTIVE_TOOL_ERRORS
        {
            return Err(format!(
                "Tool '{name}' failed {MAX_CONSECUTIVE_TOOL_ERRORS} times in a row. Stop repeating the same approach, inspect the error, or ask the user."
            ));
        }

        if matches!(name, "edit_file" | "write_file")
            && let Some((_, norm)) = extract_normalized_path(args)
        {
            self.file_read_counts.remove(&norm);
        } else if name == "read_file"
            && let Some((raw, norm)) = extract_normalized_path(args)
        {
            let count = self.file_read_counts.entry(norm).or_insert(0);
            *count += 1;
            if *count > MAX_SAME_FILE_READS {
                return Err(format!(
                    "File '{raw}' was already read {MAX_SAME_FILE_READS} times in this turn without edits. Stop re-reading it and either apply your change or summarize your findings."
                ));
            }
        }

        self.steps += 1;
        let sig = (name.to_string(), args.trim().to_string());
        if self.last_sig.as_ref() == Some(&sig) {
            self.repeat_count += 1;
            if self.repeat_count >= MAX_IDENTICAL_TOOL_CALLS {
                return Err(format!(
                    "Repeated tool '{name}' {MAX_IDENTICAL_TOOL_CALLS} times."
                ));
            }
        } else {
            self.last_sig = Some(sig.clone());
            self.repeat_count = 1;
        }

        // Detect period-2 ping-pong loops: A, B, A, B, A, B
        self.recent_sigs.push(sig);
        if self.recent_sigs.len() > 8 {
            self.recent_sigs.remove(0);
        }
        let n = self.recent_sigs.len();
        if n >= 6
            && self.recent_sigs[n - 1] == self.recent_sigs[n - 3]
            && self.recent_sigs[n - 3] == self.recent_sigs[n - 5]
            && self.recent_sigs[n - 2] == self.recent_sigs[n - 4]
            && self.recent_sigs[n - 4] == self.recent_sigs[n - 6]
            && self.recent_sigs[n - 1] != self.recent_sigs[n - 2]
        {
            return Err(format!(
                "Alternating tool loop detected ('{}' <-> '{}'). Change strategy instead of repeating the same cycle.",
                self.recent_sigs[n - 2].0,
                self.recent_sigs[n - 1].0
            ));
        }

        Ok(())
    }

    pub fn record_outcome(&mut self, name: &str, is_error: bool) {
        if is_error {
            if self.consecutive_err_tool.as_deref() == Some(name) {
                self.consecutive_err_count += 1;
            } else {
                self.consecutive_err_tool = Some(name.to_string());
                self.consecutive_err_count = 1;
            }
        } else {
            self.consecutive_err_tool = None;
            self.consecutive_err_count = 0;
        }
    }
}

#[cfg(test)]
mod tests;
