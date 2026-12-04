use serde_json::{Value, json};
use std::io;
use std::time::Duration;

pub const DEFAULT_SEARCH_TIMEOUT_SECS: u64 = 15;
pub const HTTP_USER_AGENT: &str = "snarta/0.1 (+https://github.com/snarta)";

#[derive(Debug, Clone)]
pub struct SearchResultItem {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

#[derive(Debug, Clone)]
pub struct SearchOutcome {
    pub provider: String,
    pub query: String,
    pub answer: Option<String>,
    pub results: Vec<SearchResultItem>,
    pub estimated_cost: String,
}

fn build_http_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(timeout_secs)))
        .http_status_as_error(false)
        .user_agent(HTTP_USER_AGENT)
        .build()
        .into()
}

pub(crate) fn read_json_or_http_error(
    mut resp: ureq::http::Response<ureq::Body>,
    label: &str,
) -> io::Result<Value> {
    let status = resp.status().as_u16();
    let raw = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| io::Error::other(format!("{label} read error (HTTP {status}): {e}")))?;

    if !(200..300).contains(&status) {
        let detail = extract_api_error_detail(&raw);
        return Err(io::Error::other(format!("HTTP {status}: {detail}")));
    }

    serde_json::from_str::<Value>(&raw)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{label} parse error: {e}")))
}

pub(crate) fn extract_api_error_detail(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "empty response body".to_string();
    }
    if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
        for candidate in [
            v["error"]["message"].as_str(),
            v["error"].as_str(),
            v["detail"]["error"].as_str(),
            v["detail"].as_str(),
            v["message"].as_str(),
        ] {
            if let Some(msg) = candidate.map(str::trim).filter(|s| !s.is_empty()) {
                return truncate_snippet(msg, 240);
            }
        }
    }
    truncate_snippet(trimmed, 240)
}

fn truncate_snippet(s: &str, max_chars: usize) -> String {
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.chars().count() > max_chars {
        let head: String = clean.chars().take(max_chars).collect();
        format!("{head}…")
    } else {
        clean
    }
}

pub fn execute_search_cascade(
    query: &str,
    max_results: usize,
    preferred_provider: Option<&str>,
    tavily_key: Option<&str>,
    parallel_key: Option<&str>,
    exa_key: Option<&str>,
) -> io::Result<SearchOutcome> {
    execute_search_cascade_with_firecrawl(
        query,
        max_results,
        preferred_provider,
        tavily_key,
        parallel_key,
        exa_key,
        crate::tools::get_firecrawl_api_key().as_deref(),
    )
}

pub fn execute_search_cascade_with_firecrawl(
    query: &str,
    max_results: usize,
    preferred_provider: Option<&str>,
    tavily_key: Option<&str>,
    parallel_key: Option<&str>,
    exa_key: Option<&str>,
    firecrawl_key: Option<&str>,
) -> io::Result<SearchOutcome> {
    let clean_query = query.trim();
    if clean_query.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "search query is empty",
        ));
    }

    let settings = crate::tools::get_external_service_settings();
    let cfg_provider = settings.search_provider.trim().to_ascii_lowercase();
    let effective_pref = preferred_provider
        .map(str::trim)
        .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("cascade"))
        .or_else(|| {
            (!cfg_provider.is_empty() && cfg_provider != "cascade")
                .then_some(cfg_provider.as_str())
        });

    let mut base_order: Vec<String> = if settings.cascade_order.is_empty() {
        vec![
            "tavily".to_string(),
            "parallel".to_string(),
            "exa".to_string(),
        ]
    } else {
        settings.cascade_order.clone()
    };
    if !base_order.iter().any(|p| p.eq_ignore_ascii_case("firecrawl")) {
        base_order.push("firecrawl".to_string());
    }

    let providers_to_try: Vec<String> = if let Some(pref) = effective_pref {
        let mut order = vec![pref.to_string()];
        for p in base_order {
            if !p.eq_ignore_ascii_case(pref) {
                order.push(p);
            }
        }
        order
    } else {
        base_order
    };

    let mut errors: Vec<String> = Vec::new();
    let mut attempted = 0usize;

    for p in providers_to_try {
        match p.to_ascii_lowercase().as_str() {
            "tavily" => {
                if let Some(key) = tavily_key.map(str::trim).filter(|k| !k.is_empty()) {
                    attempted += 1;
                    match search_tavily(clean_query, key, max_results) {
                        Ok(res) => return Ok(res),
                        Err(e) => errors.push(format!("Tavily: {e}")),
                    }
                }
            }
            "parallel" => {
                if let Some(key) = parallel_key.map(str::trim).filter(|k| !k.is_empty()) {
                    attempted += 1;
                    match search_parallel(clean_query, key, max_results, &settings.parallel_mode) {
                        Ok(res) => return Ok(res),
                        Err(e) => errors.push(format!("Parallel.ai: {e}")),
                    }
                }
            }
            "exa" => {
                if let Some(key) = exa_key.map(str::trim).filter(|k| !k.is_empty()) {
                    attempted += 1;
                    match search_exa(clean_query, key, max_results, &settings.exa_mode) {
                        Ok(res) => return Ok(res),
                        Err(e) => errors.push(format!("Exa.ai: {e}")),
                    }
                }
            }
            "firecrawl" => {
                if let Some(key) = firecrawl_key.map(str::trim).filter(|k| !k.is_empty()) {
                    attempted += 1;
                    match search_firecrawl_web(
                        clean_query,
                        key,
                        &settings.firecrawl_api_url,
                        max_results,
                    ) {
                        Ok(res) => return Ok(res),
                        Err(e) => errors.push(format!("Firecrawl: {e}")),
                    }
                }
            }
            _ => {}
        }
    }

    if attempted == 0 {
        return Err(io::Error::other(
            "Web search failed: no API keys configured. Configure tavily_api_key, parallel_api_key, exa_api_key, or firecrawl api_key in Settings / snarta.toml.",
        ));
    }

    Err(io::Error::other(format!(
        "Web search failed across {attempted} configured provider(s): {}",
        errors.join(" | ")
    )))
}

fn build_tavily_body(query: &str, max_results: usize) -> Value {
    json!({
        "query": query,
        "max_results": max_results.clamp(1, 10),
        "search_depth": "basic",
        "include_answer": true
    })
}

fn parse_tavily_response(query: &str, val: &Value) -> SearchOutcome {
    let answer = val["answer"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let mut items = Vec::new();
    if let Some(results) = val["results"].as_array() {
        for r in results {
            items.push(SearchResultItem {
                title: r["title"].as_str().unwrap_or("").trim().to_string(),
                url: r["url"].as_str().unwrap_or("").trim().to_string(),
                snippet: r["content"].as_str().unwrap_or("").to_string(),
            });
        }
    }

    SearchOutcome {
        provider: "Tavily".to_string(),
        query: query.to_string(),
        answer,
        results: items,
        estimated_cost: "1 credit (basic search)".to_string(),
    }
}

fn search_tavily(query: &str, api_key: &str, max_results: usize) -> io::Result<SearchOutcome> {
    let agent = build_http_agent(DEFAULT_SEARCH_TIMEOUT_SECS);
    let body = build_tavily_body(query, max_results);

    let resp = agent
        .post("https://api.tavily.com/search")
        .header("Authorization", &format!("Bearer {api_key}"))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send_json(&body)
        .map_err(|e| io::Error::other(format!("HTTP error: {e}")))?;

    let val = read_json_or_http_error(resp, "Tavily")?;
    Ok(parse_tavily_response(query, &val))
}

fn build_parallel_body(query: &str, max_results: usize, mode: &str) -> Value {
    let effective_mode = match mode.trim().to_ascii_lowercase().as_str() {
        "turbo" | "fast" | "basic" | "advanced" => mode.trim().to_ascii_lowercase(),
        _ => "fast".to_string(),
    };
    json!({
        "objective": query,
        "search_queries": [query],
        "mode": effective_mode,
        "advanced_settings": {
            "max_results": max_results.clamp(1, 10)
        }
    })
}

fn parse_parallel_response(query: &str, mode: &str, val: &Value) -> SearchOutcome {
    let mut items = Vec::new();
    if let Some(results) = val["results"].as_array() {
        for r in results {
            let snippet = if let Some(excerpts) = r["excerpts"].as_array() {
                excerpts
                    .iter()
                    .filter_map(|e| e.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" … ")
            } else {
                r["snippet"]
                    .as_str()
                    .or_else(|| r["text"].as_str())
                    .unwrap_or("")
                    .to_string()
            };
            items.push(SearchResultItem {
                title: r["title"].as_str().unwrap_or("").trim().to_string(),
                url: r["url"].as_str().unwrap_or("").trim().to_string(),
                snippet,
            });
        }
    }

    let effective_mode = if mode.trim().is_empty() {
        "fast"
    } else {
        mode.trim()
    };
    SearchOutcome {
        provider: "Parallel.ai".to_string(),
        query: query.to_string(),
        answer: None,
        results: items,
        estimated_cost: format!("Parallel /v1/search ({effective_mode})"),
    }
}

fn search_parallel(
    query: &str,
    api_key: &str,
    max_results: usize,
    mode: &str,
) -> io::Result<SearchOutcome> {
    let agent = build_http_agent(DEFAULT_SEARCH_TIMEOUT_SECS);
    let body = build_parallel_body(query, max_results, mode);

    let resp = agent
        .post("https://api.parallel.ai/v1/search")
        .header("x-api-key", api_key)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send_json(&body)
        .map_err(|e| io::Error::other(format!("HTTP error: {e}")))?;

    let val = read_json_or_http_error(resp, "Parallel.ai")?;
    Ok(parse_parallel_response(query, mode, &val))
}

fn build_exa_body(query: &str, max_results: usize, mode: &str) -> Value {
    let effective_mode = if mode.trim().is_empty() {
        "auto"
    } else {
        mode.trim()
    };
    json!({
        "query": query,
        "type": effective_mode,
        "numResults": max_results.clamp(1, 10),
        "contents": {
            "text": { "maxCharacters": 800 }
        }
    })
}

fn parse_exa_response(query: &str, mode: &str, val: &Value) -> SearchOutcome {
    let answer = val["output"]["content"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from);

    let mut items = Vec::new();
    if let Some(results) = val["results"].as_array() {
        for r in results {
            let snippet = r["text"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .or_else(|| {
                    r["highlights"].as_array().map(|arr| {
                        arr.iter()
                            .filter_map(|h| h.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .collect::<Vec<_>>()
                            .join(" … ")
                    })
                })
                .unwrap_or_default();
            items.push(SearchResultItem {
                title: r["title"].as_str().unwrap_or("").trim().to_string(),
                url: r["url"].as_str().unwrap_or("").trim().to_string(),
                snippet,
            });
        }
    }

    let effective_mode = if mode.trim().is_empty() {
        "auto"
    } else {
        mode.trim()
    };
    SearchOutcome {
        provider: "Exa.ai".to_string(),
        query: query.to_string(),
        answer,
        results: items,
        estimated_cost: format!("Exa /search ({effective_mode})"),
    }
}

fn search_exa(
    query: &str,
    api_key: &str,
    max_results: usize,
    mode: &str,
) -> io::Result<SearchOutcome> {
    let agent = build_http_agent(DEFAULT_SEARCH_TIMEOUT_SECS);
    let body = build_exa_body(query, max_results, mode);

    let resp = agent
        .post("https://api.exa.ai/search")
        .header("x-api-key", api_key)
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send_json(&body)
        .map_err(|e| io::Error::other(format!("HTTP error: {e}")))?;

    let val = read_json_or_http_error(resp, "Exa.ai")?;
    Ok(parse_exa_response(query, mode, &val))
}

fn search_firecrawl_web(
    query: &str,
    api_key: &str,
    api_url: &str,
    max_results: usize,
) -> io::Result<SearchOutcome> {
    let agent = build_http_agent(DEFAULT_SEARCH_TIMEOUT_SECS);
    let base = api_url.trim().trim_end_matches('/');
    let base = if base.is_empty() {
        crate::config::DEFAULT_FIRECRAWL_API_URL
    } else {
        base
    };
    let url = format!("{base}/v2/search");
    let body = json!({
        "query": query,
        "limit": max_results.clamp(1, 10),
        "sources": ["web"]
    });

    let resp = agent
        .post(&url)
        .header("Authorization", &format!("Bearer {api_key}"))
        .header("Accept", "application/json")
        .header("Content-Type", "application/json")
        .send_json(&body)
        .map_err(|e| io::Error::other(format!("HTTP error: {e}")))?;

    let val = read_json_or_http_error(resp, "Firecrawl")?;
    let mut items = Vec::new();
    let list = val["data"]["web"]
        .as_array()
        .or_else(|| val["data"].as_array());
    if let Some(results) = list {
        for r in results {
            items.push(SearchResultItem {
                title: r["title"].as_str().unwrap_or("").trim().to_string(),
                url: r["url"].as_str().unwrap_or("").trim().to_string(),
                snippet: r["description"]
                    .as_str()
                    .or_else(|| r["markdown"].as_str())
                    .unwrap_or("")
                    .to_string(),
            });
        }
    }

    Ok(SearchOutcome {
        provider: "Firecrawl".to_string(),
        query: query.to_string(),
        answer: None,
        results: items,
        estimated_cost: "Firecrawl /v2/search (web)".to_string(),
    })
}

pub fn format_search_results(outcome: &SearchOutcome) -> String {
    if outcome.results.is_empty() && outcome.answer.is_none() {
        return format!(
            "Provider {} returned no results for query \"{}\".",
            outcome.provider, outcome.query
        );
    }

    let mut out = format!(
        "### Search results [{}] ({}):\n\n",
        outcome.provider, outcome.estimated_cost
    );

    if let Some(ans) = &outcome.answer {
        out.push_str(&format!("**Summary:** {}\n\n", truncate_snippet(ans, 600)));
    }

    for (idx, r) in outcome.results.iter().enumerate() {
        let snippet_short = truncate_snippet(&r.snippet, 320);
        let title = if r.title.is_empty() {
            r.url.as_str()
        } else {
            r.title.as_str()
        };
        out.push_str(&format!(
            "{}. [{}]({})\n   {}\n\n",
            idx + 1,
            title,
            r.url,
            snippet_short
        ));
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_parallel_v1_payload_per_docs() {
        let body = build_parallel_body("rust async", 5, "fast");
        assert_eq!(body["objective"].as_str(), Some("rust async"));
        assert_eq!(body["search_queries"], json!(["rust async"]));
        assert_eq!(body["mode"].as_str(), Some("fast"));
        assert_eq!(body["advanced_settings"]["max_results"].as_u64(), Some(5));
        assert!(body.get("query").is_none());
        assert!(body.get("max_results").is_none());
    }

    #[test]
    fn parses_parallel_v1_excerpts_response() {
        let raw = json!({
            "search_id": "search_123",
            "results": [{
                "url": "https://rust-lang.org/",
                "title": "  Rust Programming Language  ",
                "publish_date": null,
                "excerpts": ["First excerpt.", "Second excerpt."]
            }]
        });
        let out = parse_parallel_response("rust", "fast", &raw);
        assert_eq!(out.results.len(), 1);
        assert_eq!(out.results[0].title, "Rust Programming Language");
        assert_eq!(out.results[0].snippet, "First excerpt. … Second excerpt.");
    }

    #[test]
    fn builds_tavily_and_parses_answer_and_results() {
        let body = build_tavily_body("rust", 5);
        assert!(body.get("api_key").is_none());
        assert_eq!(body["query"].as_str(), Some("rust"));
        assert_eq!(body["include_answer"].as_bool(), Some(true));

        let resp = json!({
            "answer": "Rust is a systems language.",
            "results": [{
                "title": "Rust",
                "url": "https://rust-lang.org/",
                "content": "Blazingly fast."
            }]
        });
        let out = parse_tavily_response("rust", &resp);
        assert_eq!(out.answer.as_deref(), Some("Rust is a systems language."));
        assert_eq!(out.results.len(), 1);
        let formatted = format_search_results(&out);
        assert!(formatted.contains("**Summary:** Rust is a systems language."));
    }

    #[test]
    fn parses_exa_text_and_highlights_fallback() {
        let resp = json!({
            "results": [
                {"title": "A", "url": "https://a.test", "text": "body text"},
                {"title": "B", "url": "https://b.test", "highlights": ["h1", "h2"]}
            ]
        });
        let out = parse_exa_response("test", "auto", &resp);
        assert_eq!(out.results.len(), 2);
        assert_eq!(out.results[0].snippet, "body text");
        assert_eq!(out.results[1].snippet, "h1 … h2");
    }
}
