use crate::tools::web_search::{HTTP_USER_AGENT, read_json_or_http_error};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const FIRECRAWL_TIMEOUT_SECS: u64 = 30;
const MAX_TOOL_TEXT_CHARS: usize = 24_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlexandriaCapability {
    pub provider: String,
    pub capability: String,
    pub credits_cost: Option<u64>,
    pub description: String,
    pub options_schema: Option<Value>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct FirecrawlCreditState {
    pub spent_credits: u64,
    pub last_updated_utc: String,
}

pub struct AlexandriaTracker {
    state: Mutex<FirecrawlCreditState>,
}

impl Default for AlexandriaTracker {
    fn default() -> Self {
        Self {
            state: Mutex::new(FirecrawlCreditState::default()),
        }
    }
}

impl AlexandriaTracker {
    pub fn global() -> &'static AlexandriaTracker {
        static TRACKER: OnceLock<AlexandriaTracker> = OnceLock::new();
        TRACKER.get_or_init(AlexandriaTracker::default)
    }

    pub fn ensure_loaded(&self, life_dir: &Path) {
        static LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !LOADED.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.load_from_life(life_dir);
        }
    }

    pub fn load_from_life(&self, life_dir: &Path) {
        let p = life_dir.join("firecrawl_credits.json");
        if let Ok(data) = fs::read_to_string(&p)
            && let Ok(loaded) = serde_json::from_str::<FirecrawlCreditState>(&data)
            && let Ok(mut st) = self.state.lock()
        {
            *st = loaded;
        }
    }

    pub fn spent_credits(&self, life_dir: &Path) -> u64 {
        self.ensure_loaded(life_dir);
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .spent_credits
    }

    pub fn record_spent(&self, life_dir: &Path, credits: u64) {
        if credits == 0 {
            return;
        }
        self.ensure_loaded(life_dir);
        let _ = fs::create_dir_all(life_dir);
        if let Ok(mut st) = self.state.lock() {
            st.spent_credits += credits;
            st.last_updated_utc = crate::log::date_stamp_utc();
            let p = life_dir.join("firecrawl_credits.json");
            if let Ok(j) = serde_json::to_string_pretty(&*st) {
                let _ = fs::write(p, j);
            }
        }
    }
}

fn build_firecrawl_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .user_agent(HTTP_USER_AGENT)
        .build()
        .into()
}

fn firecrawl_base_url() -> String {
    let settings = crate::tools::get_external_service_settings();
    let trimmed = settings.firecrawl_api_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        crate::config::DEFAULT_FIRECRAWL_API_URL.to_string()
    } else {
        trimmed.to_string()
    }
}

fn check_credit_limit(life_dir: &Path) -> io::Result<()> {
    let settings = crate::tools::get_external_service_settings();
    if settings.firecrawl_monthly_credit_limit > 0 {
        let spent = AlexandriaTracker::global().spent_credits(life_dir);
        if spent >= settings.firecrawl_monthly_credit_limit {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!(
                    "Firecrawl monthly credit limit reached ({spent}/{}).",
                    settings.firecrawl_monthly_credit_limit
                ),
            ));
        }
    }
    Ok(())
}

fn extract_credits_used(val: &Value, default_cost: u64) -> u64 {
    val["creditsUsed"]
        .as_u64()
        .or_else(|| val["credits_used"].as_u64())
        .or_else(|| val["creditsCost"].as_u64())
        .or_else(|| val["cost"].as_u64())
        .or_else(|| val["data"]["metadata"]["creditsUsed"].as_u64())
        .or_else(|| val["metadata"]["creditsUsed"].as_u64())
        .unwrap_or(default_cost)
}

fn truncate_output(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let head: String = s.chars().take(max_chars).collect();
    format!("{head}\n\n... [truncated to {max_chars} chars]")
}

fn default_scrape_formats() -> Vec<String> {
    let mode = crate::tools::get_external_service_settings()
        .firecrawl_mode
        .trim()
        .to_ascii_lowercase();
    match mode.as_str() {
        "html" => vec!["html".to_string()],
        "rawhtml" | "raw_html" => vec!["rawHtml".to_string()],
        "links" => vec!["links".to_string()],
        "summary" => vec!["summary".to_string()],
        _ => vec!["markdown".to_string()],
    }
}

fn post_firecrawl(api_key: &str, path: &str, body: &Value, label: &str) -> io::Result<Value> {
    let url = format!("{}{}", firecrawl_base_url(), path);
    let agent = build_firecrawl_agent(FIRECRAWL_TIMEOUT_SECS);
    let resp = agent
        .post(&url)
        .header("Authorization", &format!("Bearer {}", api_key.trim()))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send_json(body)
        .map_err(|e| io::Error::other(format!("{label} HTTP error: {e}")))?;

    read_json_or_http_error(resp, label)
}

fn get_firecrawl(api_key: &str, path: &str, label: &str) -> io::Result<Value> {
    let url = format!("{}{}", firecrawl_base_url(), path);
    let agent = build_firecrawl_agent(FIRECRAWL_TIMEOUT_SECS);
    let resp = agent
        .get(&url)
        .header("Authorization", &format!("Bearer {}", api_key.trim()))
        .header("Accept", "application/json")
        .call()
        .map_err(|e| io::Error::other(format!("{label} HTTP error: {e}")))?;

    read_json_or_http_error(resp, label)
}

// ---------------------------------------------------------------------------
// Firecrawl v2 core endpoints: scrape, search, map, crawl
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct FirecrawlScrapeOptions {
    pub formats: Vec<String>,
    pub only_main_content: Option<bool>,
    pub wait_for: Option<u64>,
    pub json_prompt: Option<String>,
    pub json_schema: Option<Value>,
}

fn build_firecrawl_scrape_body(url: &str, opts: &FirecrawlScrapeOptions) -> Value {
    let mut formats = if opts.formats.is_empty() {
        default_scrape_formats()
    } else {
        opts.formats.clone()
    };

    let wants_json = opts.json_prompt.is_some() || opts.json_schema.is_some();
    let mut format_values: Vec<Value> = Vec::new();
    let mut added_json = false;

    for f in &formats {
        let norm = f.trim();
        if norm.is_empty() {
            continue;
        }
        if norm.eq_ignore_ascii_case("json") && wants_json {
            let mut fmt_obj = Map::new();
            fmt_obj.insert("type".to_string(), json!("json"));
            if let Some(p) = &opts.json_prompt
                && !p.trim().is_empty()
            {
                fmt_obj.insert("prompt".to_string(), json!(p.trim()));
            }
            if let Some(schema) = &opts.json_schema
                && schema.is_object()
            {
                fmt_obj.insert("schema".to_string(), schema.clone());
            }
            format_values.push(Value::Object(fmt_obj));
            added_json = true;
        } else {
            format_values.push(json!(norm));
        }
    }

    if wants_json && !added_json {
        let mut fmt_obj = Map::new();
        fmt_obj.insert("type".to_string(), json!("json"));
        if let Some(p) = &opts.json_prompt
            && !p.trim().is_empty()
        {
            fmt_obj.insert("prompt".to_string(), json!(p.trim()));
        }
        if let Some(schema) = &opts.json_schema
            && schema.is_object()
        {
            fmt_obj.insert("schema".to_string(), schema.clone());
        }
        format_values.push(Value::Object(fmt_obj));
    }

    if format_values.is_empty() {
        formats = vec!["markdown".to_string()];
        format_values.push(json!(formats[0]));
    }

    let mut body = Map::new();
    body.insert("url".to_string(), json!(url));
    body.insert("formats".to_string(), Value::Array(format_values));
    if let Some(only_main) = opts.only_main_content {
        body.insert("onlyMainContent".to_string(), json!(only_main));
    }
    if let Some(ms) = opts.wait_for {
        body.insert("waitFor".to_string(), json!(ms.min(15_000)));
    }
    Value::Object(body)
}

fn format_firecrawl_scrape_response(val: &Value) -> String {
    let data = &val["data"];
    let mut sections: Vec<String> = Vec::new();

    if let Some(title) = data["metadata"]["title"].as_str().filter(|s| !s.trim().is_empty()) {
        let src = data["metadata"]["sourceURL"].as_str().unwrap_or("");
        if src.is_empty() {
            sections.push(format!("# {}", title.trim()));
        } else {
            sections.push(format!("# {} ({})", title.trim(), src));
        }
    }
    if let Some(summary) = data["summary"].as_str().filter(|s| !s.trim().is_empty()) {
        sections.push(format!("### Summary\n{}", summary.trim()));
    }
    if let Some(json_val) = data.get("json").filter(|v| !v.is_null()) {
        let pretty = serde_json::to_string_pretty(json_val).unwrap_or_default();
        sections.push(format!("### Extracted JSON\n```json\n{pretty}\n```"));
    }
    if let Some(md) = data["markdown"].as_str().filter(|s| !s.trim().is_empty()) {
        sections.push(md.trim().to_string());
    } else if let Some(html) = data["html"]
        .as_str()
        .or_else(|| data["rawHtml"].as_str())
        .filter(|s| !s.trim().is_empty())
    {
        sections.push(html.trim().to_string());
    }
    if let Some(links) = data["links"].as_array().filter(|a| !a.is_empty()) {
        let list: Vec<String> = links
            .iter()
            .take(80)
            .filter_map(|v| v.as_str())
            .map(|u| format!("- {u}"))
            .collect();
        if !list.is_empty() {
            sections.push(format!("### Links ({} total)\n{}", links.len(), list.join("\n")));
        }
    }

    if sections.is_empty() {
        serde_json::to_string_pretty(val).unwrap_or_default()
    } else {
        truncate_output(&sections.join("\n\n"), MAX_TOOL_TEXT_CHARS)
    }
}

pub fn firecrawl_scrape(
    life_dir: &Path,
    api_key: &str,
    url: &str,
    opts: &FirecrawlScrapeOptions,
) -> io::Result<(String, u64)> {
    let clean_url = url.trim();
    if clean_url.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "url is empty"));
    }
    check_credit_limit(life_dir)?;

    let body = build_firecrawl_scrape_body(clean_url, opts);
    let val = post_firecrawl(api_key, "/v2/scrape", &body, "Firecrawl scrape")?;
    let cost = extract_credits_used(&val, 1);
    AlexandriaTracker::global().record_spent(life_dir, cost);

    Ok((format_firecrawl_scrape_response(&val), cost))
}

pub fn firecrawl_search(
    life_dir: &Path,
    api_key: &str,
    query: &str,
    limit: usize,
    sources: &[String],
    scrape_formats: &[String],
) -> io::Result<(String, u64)> {
    let clean_query = query.trim();
    if clean_query.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "query is empty"));
    }
    check_credit_limit(life_dir)?;

    let effective_sources: Vec<String> = if sources.is_empty() {
        vec!["web".to_string()]
    } else {
        sources
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| matches!(s.as_str(), "web" | "news" | "images"))
            .collect()
    };
    let effective_sources = if effective_sources.is_empty() {
        vec!["web".to_string()]
    } else {
        effective_sources
    };

    let mut body = Map::new();
    body.insert("query".to_string(), json!(clean_query));
    body.insert("limit".to_string(), json!(limit.clamp(1, 10)));
    body.insert("sources".to_string(), json!(effective_sources));
    if !scrape_formats.is_empty() {
        body.insert(
            "scrapeOptions".to_string(),
            json!({ "formats": scrape_formats }),
        );
    }

    let val = post_firecrawl(
        api_key,
        "/v2/search",
        &Value::Object(body),
        "Firecrawl search",
    )?;
    let cost = extract_credits_used(&val, 1);
    AlexandriaTracker::global().record_spent(life_dir, cost);

    Ok((format_firecrawl_search_response(clean_query, &val), cost))
}

fn format_firecrawl_search_response(query: &str, val: &Value) -> String {
    let mut out = String::new();
    let mut total = 0usize;

    for (bucket, label) in [("web", "Web"), ("news", "News"), ("images", "Images")] {
        if let Some(items) = val["data"][bucket].as_array().filter(|a| !a.is_empty()) {
            out.push_str(&format!("### Firecrawl {label} results for \"{query}\":\n\n"));
            for (idx, item) in items.iter().enumerate() {
                total += 1;
                let title = item["title"]
                    .as_str()
                    .or_else(|| item["url"].as_str())
                    .unwrap_or("(untitled)")
                    .trim();
                let url = item["url"]
                    .as_str()
                    .or_else(|| item["imageUrl"].as_str())
                    .unwrap_or("")
                    .trim();
                let desc = item["description"]
                    .as_str()
                    .or_else(|| item["snippet"].as_str())
                    .unwrap_or("")
                    .trim();
                out.push_str(&format!("{}. [{}]({})\n", idx + 1, title, url));
                if !desc.is_empty() {
                    let clean_desc = desc.split_whitespace().collect::<Vec<_>>().join(" ");
                    let short: String = clean_desc.chars().take(320).collect();
                    out.push_str(&format!("   {short}\n"));
                }
                if let Some(md) = item["markdown"].as_str().filter(|s| !s.trim().is_empty()) {
                    let excerpt: String = md.trim().chars().take(1200).collect();
                    out.push_str(&format!("   --- content ---\n   {excerpt}\n"));
                }
                out.push('\n');
            }
        }
    }

    if total == 0 {
        return format!("Firecrawl search returned no results for \"{query}\".");
    }
    truncate_output(&out, MAX_TOOL_TEXT_CHARS)
}

pub fn firecrawl_map(
    life_dir: &Path,
    api_key: &str,
    url: &str,
    search: Option<&str>,
    limit: usize,
    include_subdomains: bool,
) -> io::Result<(String, u64)> {
    let clean_url = url.trim();
    if clean_url.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "url is empty"));
    }
    check_credit_limit(life_dir)?;

    let mut body = Map::new();
    body.insert("url".to_string(), json!(clean_url));
    body.insert("limit".to_string(), json!(limit.clamp(1, 200)));
    body.insert("includeSubdomains".to_string(), json!(include_subdomains));
    if let Some(s) = search.map(str::trim).filter(|s| !s.is_empty()) {
        body.insert("search".to_string(), json!(s));
    }

    let val = post_firecrawl(api_key, "/v2/map", &Value::Object(body), "Firecrawl map")?;
    let cost = extract_credits_used(&val, 1);
    AlexandriaTracker::global().record_spent(life_dir, cost);

    Ok((format_firecrawl_map_response(clean_url, &val), cost))
}

fn format_firecrawl_map_response(url: &str, val: &Value) -> String {
    let Some(links) = val["links"].as_array() else {
        return format!("Firecrawl map returned no links for {url}.");
    };
    if links.is_empty() {
        return format!("Firecrawl map returned no links for {url}.");
    }

    let mut out = format!("### Mapped {} URL(s) from {url}:\n\n", links.len());
    for (idx, item) in links.iter().take(120).enumerate() {
        if let Some(u) = item.as_str() {
            out.push_str(&format!("{}. {u}\n", idx + 1));
        } else if let Some(u) = item["url"].as_str() {
            let title = item["title"].as_str().unwrap_or("").trim();
            if title.is_empty() {
                out.push_str(&format!("{}. {u}\n", idx + 1));
            } else {
                out.push_str(&format!("{}. [{title}]({u})\n", idx + 1));
            }
        }
    }
    if links.len() > 120 {
        out.push_str(&format!("\n... and {} more URLs", links.len() - 120));
    }
    out
}

pub fn firecrawl_crawl(
    life_dir: &Path,
    api_key: &str,
    url: &str,
    limit: usize,
    max_depth: Option<u32>,
    include_paths: &[String],
    exclude_paths: &[String],
    formats: &[String],
) -> io::Result<(String, u64)> {
    let clean_url = url.trim();
    if clean_url.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "url is empty"));
    }
    check_credit_limit(life_dir)?;

    let effective_formats = if formats.is_empty() {
        default_scrape_formats()
    } else {
        formats.to_vec()
    };

    let mut body = Map::new();
    body.insert("url".to_string(), json!(clean_url));
    body.insert("limit".to_string(), json!(limit.clamp(1, 20)));
    if let Some(depth) = max_depth {
        body.insert("maxDiscoveryDepth".to_string(), json!(depth.min(5)));
    }
    if !include_paths.is_empty() {
        body.insert("includePaths".to_string(), json!(include_paths));
    }
    if !exclude_paths.is_empty() {
        body.insert("excludePaths".to_string(), json!(exclude_paths));
    }
    body.insert(
        "scrapeOptions".to_string(),
        json!({ "formats": effective_formats }),
    );

    let start = post_firecrawl(
        api_key,
        "/v2/crawl",
        &Value::Object(body),
        "Firecrawl crawl",
    )?;
    let job_id = start["id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| io::Error::other(format!("Firecrawl crawl did not return job id: {start}")))?;

    let deadline = Instant::now() + Duration::from_secs(25);
    let mut latest = Value::Null;
    loop {
        std::thread::sleep(Duration::from_millis(1200));
        latest = get_firecrawl(api_key, &format!("/v2/crawl/{job_id}"), "Firecrawl crawl status")?;
        let status = latest["status"].as_str().unwrap_or("");
        if matches!(status, "completed" | "failed" | "cancelled") || Instant::now() >= deadline {
            break;
        }
    }

    let cost = extract_credits_used(&latest, 1);
    AlexandriaTracker::global().record_spent(life_dir, cost);

    let status = latest["status"].as_str().unwrap_or("unknown");
    let completed = latest["completed"].as_u64().unwrap_or(0);
    let total = latest["total"].as_u64().unwrap_or(0);

    let mut out = format!(
        "### Firecrawl crawl `{job_id}` (status: {status}, pages: {completed}/{total}):\n\n"
    );
    if let Some(pages) = latest["data"].as_array() {
        for (idx, page) in pages.iter().enumerate() {
            let src = page["metadata"]["sourceURL"]
                .as_str()
                .or_else(|| page["url"].as_str())
                .unwrap_or("(unknown)");
            let title = page["metadata"]["title"].as_str().unwrap_or("").trim();
            out.push_str(&format!("#### {}. {} ({})\n", idx + 1, if title.is_empty() { src } else { title }, src));
            if let Some(md) = page["markdown"].as_str().filter(|s| !s.trim().is_empty()) {
                let excerpt: String = md.trim().chars().take(2500).collect();
                out.push_str(&excerpt);
                out.push_str("\n\n");
            }
        }
    }

    Ok((truncate_output(&out, MAX_TOOL_TEXT_CHARS), cost))
}

// ---------------------------------------------------------------------------
// Firecrawl Alexandria (third-party data provider discovery & execution)
// ---------------------------------------------------------------------------

pub fn parse_alexandria_capabilities(val: &Value) -> Vec<AlexandriaCapability> {
    let list = val["data"]["tools"]
        .as_array()
        .or_else(|| val["data"]["alexandria"].as_array())
        .or_else(|| val["tools"].as_array())
        .or_else(|| val["data"].as_array())
        .or_else(|| val["results"].as_array());

    let Some(items) = list else {
        return Vec::new();
    };

    items
        .iter()
        .map(|item| {
            let provider = item["provider"]
                .as_str()
                .unwrap_or("unknown")
                .trim()
                .to_string();
            let capability = item["capability"]
                .as_str()
                .or_else(|| item["address"].as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let credits_cost = item["creditsCost"]
                .as_u64()
                .or_else(|| item["price"].as_u64())
                .or_else(|| item["credits"].as_u64());
            let description = item["description"]
                .as_str()
                .or_else(|| item["summary"].as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let options_schema = item.get("options").filter(|v| !v.is_null()).cloned();
            AlexandriaCapability {
                provider,
                capability,
                credits_cost,
                description,
                options_schema,
            }
        })
        .collect()
}

pub fn alexandria_discover(
    api_key: &str,
    query: &str,
    limit: usize,
) -> io::Result<Vec<AlexandriaCapability>> {
    let clean_query = query.trim();
    if clean_query.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "query is empty",
        ));
    }

    let body = json!({
        "query": clean_query,
        "sources": ["alexandria"],
        "limit": limit.clamp(1, 20)
    });

    let val = post_firecrawl(api_key, "/v2/search", &body, "Alexandria search")?;
    Ok(parse_alexandria_capabilities(&val))
}

pub fn alexandria_scrape(
    life_dir: &Path,
    api_key: &str,
    provider: &str,
    capability: &str,
    options: Value,
) -> io::Result<(String, u64)> {
    let clean_provider = provider.trim();
    let clean_cap = capability.trim();
    if clean_provider.is_empty() || clean_cap.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "provider and capability are required (discover them first via alexandria_search)",
        ));
    }
    check_credit_limit(life_dir)?;

    let body = json!({
        "alexandria": {
            "provider": clean_provider,
            "capability": clean_cap,
            "options": options
        }
    });

    let val = post_firecrawl(api_key, "/v2/scrape", &body, "Alexandria scrape")?;

    // Check for item-level error or terms acceptance requirement inside a 200 wrapper
    if let Some(err_str) = val["error"]
        .as_str()
        .or_else(|| val["data"]["error"].as_str())
        .or_else(|| val["data"]["alexandria"]["error"].as_str())
    {
        if let Some(action_url) = val["requiresAction"]["url"]
            .as_str()
            .or_else(|| val["data"]["requiresAction"]["url"].as_str())
        {
            return Err(io::Error::other(format!(
                "Alexandria provider requires action ({err_str}): {action_url}"
            )));
        }
        return Err(io::Error::other(format!("Alexandria error: {err_str}")));
    }

    let cost = extract_credits_used(&val, 1);
    AlexandriaTracker::global().record_spent(life_dir, cost);

    let content = if let Some(markdown) = val["data"]["markdown"].as_str() {
        markdown.to_string()
    } else if let Some(text) = val["data"]["text"].as_str() {
        text.to_string()
    } else if let Some(alex) = val["data"].get("alexandria").filter(|v| !v.is_null()) {
        serde_json::to_string_pretty(alex).unwrap_or_default()
    } else if let Some(data) = val.get("data").filter(|v| !v.is_null()) {
        serde_json::to_string_pretty(data).unwrap_or_default()
    } else {
        serde_json::to_string_pretty(&val).unwrap_or_default()
    };

    Ok((truncate_output(&content, MAX_TOOL_TEXT_CHARS), cost))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_alexandria_v2_data_tools_response() {
        let resp = json!({
            "success": true,
            "data": {
                "tools": [
                    {
                        "provider": "blitzapi",
                        "capability": "companies/tam-by-people",
                        "description": "Find distinct companies.",
                        "creditsCost": 10,
                        "options": {
                            "type": "object",
                            "properties": { "limit": { "type": "integer" } }
                        }
                    }
                ]
            }
        });
        let caps = parse_alexandria_capabilities(&resp);
        assert_eq!(caps.len(), 1);
        assert_eq!(caps[0].provider, "blitzapi");
        assert_eq!(caps[0].capability, "companies/tam-by-people");
        assert_eq!(caps[0].credits_cost, Some(10));
        assert!(caps[0].options_schema.is_some());
    }

    #[test]
    fn builds_firecrawl_scrape_body_with_json_extraction() {
        let opts = FirecrawlScrapeOptions {
            formats: vec!["markdown".into(), "json".into()],
            only_main_content: Some(true),
            wait_for: Some(1500),
            json_prompt: Some("Extract title and price".into()),
            json_schema: Some(json!({"type": "object"})),
        };
        let body = build_firecrawl_scrape_body("https://example.com", &opts);
        assert_eq!(body["url"], "https://example.com");
        assert_eq!(body["onlyMainContent"], true);
        assert_eq!(body["waitFor"], 1500);
        let formats = body["formats"].as_array().unwrap();
        assert_eq!(formats.len(), 2);
        assert_eq!(formats[0], "markdown");
        assert_eq!(formats[1]["type"], "json");
        assert_eq!(formats[1]["prompt"], "Extract title and price");
    }

    #[test]
    fn formats_firecrawl_search_and_map_responses() {
        let search_val = json!({
            "success": true,
            "data": {
                "web": [{
                    "url": "https://rust-lang.org",
                    "title": "Rust",
                    "description": "Systems language"
                }]
            }
        });
        let s_out = format_firecrawl_search_response("rust", &search_val);
        assert!(s_out.contains("[Rust](https://rust-lang.org)"));

        let map_val = json!({
            "success": true,
            "links": [
                {"url": "https://example.com/docs", "title": "Docs"},
                "https://example.com/blog"
            ]
        });
        let m_out = format_firecrawl_map_response("https://example.com", &map_val);
        assert!(m_out.contains("[Docs](https://example.com/docs)"));
        assert!(m_out.contains("https://example.com/blog"));
    }
}
