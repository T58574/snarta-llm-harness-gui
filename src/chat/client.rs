use crate::config::ModelSettings;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

pub const STREAM_TIMEOUT_SECS: u64 = 600;

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ToolCallItem {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum StreamEvent {
    ReasoningDelta(String),
    ContentDelta(String),
    ToolCallProgress(Vec<ToolCallItem>),
    Done {
        content: String,
        reasoning: Option<String>,
        tool_calls: Vec<ToolCallItem>,
        gen_tps: f64,
        prompt_tokens: Option<u32>,
        completion_tokens: Option<u32>,
    },
    Cancelled {
        partial_content: String,
        partial_reasoning: Option<String>,
    },
    Error(String),
}

pub struct ActiveStream {
    pub rx: Receiver<StreamEvent>,
    pub cancel: Arc<AtomicBool>,
}

impl ActiveStream {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

pub fn spawn_chat_stream(
    host: String,
    port: u16,
    api_key: Option<String>,
    messages: Vec<Value>,
    settings: ModelSettings,
    tools: Option<Value>,
    supports_enable_thinking: bool,
) -> ActiveStream {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel);

    thread::spawn(move || {
        run_sse_stream(
            &host,
            port,
            api_key.as_deref(),
            messages,
            &settings,
            tools,
            supports_enable_thinking,
            &tx,
            &cancel_clone,
        );
    });

    ActiveStream { rx, cancel }
}

#[allow(clippy::too_many_arguments)]
fn run_sse_stream(
    host: &str,
    port: u16,
    api_key: Option<&str>,
    messages: Vec<Value>,
    settings: &ModelSettings,
    tools: Option<Value>,
    supports_enable_thinking: bool,
    tx: &Sender<StreamEvent>,
    cancel: &Arc<AtomicBool>,
) {
    if !crate::config::is_loopback_host(host) {
        let _ = tx.send(StreamEvent::Error(format!(
            "refusing to connect to non-loopback host '{host}'"
        )));
        return;
    }
    let url = format!(
        "http://{}:{port}/v1/chat/completions",
        crate::server::launch::format_host_for_url(host)
    );
    let mut body = json!({
        "messages": messages,
        "stream": true,
        "timings_per_token": true,
        "stream_options": { "include_usage": true },
        "temperature": settings.temperature,
        "top_k": settings.top_k,
        "top_p": settings.top_p,
        "min_p": settings.min_p,
        "repeat_penalty": settings.repeat_penalty,
        "max_tokens": settings.max_tokens,
    });
    apply_reasoning_request_fields(&mut body, &settings.reasoning_effort, supports_enable_thinking);
    if let Some(t) = tools {
        body["tools"] = t;
    }

    let agent = crate::server::launch::local_http_agent(Duration::from_secs(STREAM_TIMEOUT_SECS));

    let mut req = agent.post(&url);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.header("Authorization", &format!("Bearer {key}"));
    }

    let mut resp = match req.send_json(&body) {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(StreamEvent::Error(format!("llama.cpp error: {e}")));
            return;
        }
    };

    let status = resp.status().as_u16();
    if status >= 400 {
        let raw = resp.body_mut().read_to_string().unwrap_or_default();
        let _ = tx.send(StreamEvent::Error(format_http_error(status, &raw)));
        return;
    }

    let reader = BufReader::new(resp.body_mut().as_reader());
    let mut full_content = String::new();
    let mut full_reasoning = String::new();
    let mut tool_calls: Vec<ToolCallItem> = Vec::new();
    let mut server_gen_tps: Option<f64> = None;
    let mut prompt_tokens: Option<u32> = None;
    let mut completion_tokens: Option<u32> = None;
    let mut last_rep_check_content = 0usize;
    let mut last_rep_check_reasoning = 0usize;
    let mut repetition_stopped = false;

    for line_res in reader.lines() {
        if cancel.load(Ordering::SeqCst) {
            let _ = tx.send(StreamEvent::Cancelled {
                partial_content: full_content,
                partial_reasoning: (!full_reasoning.is_empty()).then_some(full_reasoning),
            });
            return;
        }
        let line = match line_res {
            Ok(l) => l,
            Err(e) => {
                let _ = tx.send(StreamEvent::Error(format!("Refusal SSE: {e}")));
                return;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with("data:") {
            continue;
        }
        let payload = trimmed.trim_start_matches("data:").trim();
        if payload == "[DONE]" {
            break;
        }
        let Ok(chunk) = serde_json::from_str::<SseChunk>(payload) else {
            continue;
        };
        if let Some(t) = chunk.timings
            && t.predicted_per_second > 0.0
        {
            server_gen_tps = Some(t.predicted_per_second);
        }
        if let Some(u) = chunk.usage {
            if u.prompt_tokens > 0 {
                prompt_tokens = Some(u.prompt_tokens);
            }
            if u.completion_tokens > 0 {
                completion_tokens = Some(u.completion_tokens);
            }
        }
        for choice in chunk.choices {
            if let Some(r_delta) = choice
                .delta
                .reasoning_content
                .or(choice.delta.reasoning)
                .filter(|s| !s.is_empty())
            {
                let clean_r = strip_raw_thought_markers(&r_delta);
                if !clean_r.is_empty() {
                    full_reasoning.push_str(&clean_r);
                    let _ = tx.send(StreamEvent::ReasoningDelta(clean_r));
                    if full_reasoning.len().saturating_sub(last_rep_check_reasoning) >= 160 {
                        last_rep_check_reasoning = full_reasoning.len();
                        if detect_stream_repetition(&full_reasoning) {
                            repetition_stopped = true;
                            break;
                        }
                    }
                }
            }
            if let Some(c_delta) = choice.delta.content.filter(|s| !s.is_empty()) {
                full_content.push_str(&c_delta);
                let _ = tx.send(StreamEvent::ContentDelta(c_delta));
                if full_content.len().saturating_sub(last_rep_check_content) >= 160 {
                    last_rep_check_content = full_content.len();
                    if detect_stream_repetition(&full_content) {
                        repetition_stopped = true;
                        break;
                    }
                }
            }
            if let Some(tcs) = choice.delta.tool_calls {
                for tc in tcs {
                    let idx = tc.index.unwrap_or(0);
                    while tool_calls.len() <= idx {
                        tool_calls.push(ToolCallItem::default());
                    }
                    if let Some(id) = tc.id {
                        tool_calls[idx].id = id;
                    }
                    if let Some(f) = tc.function {
                        if let Some(n) = f.name {
                            tool_calls[idx].name.push_str(&n);
                        }
                        if let Some(a) = f.arguments {
                            tool_calls[idx].arguments.push_str(&a);
                        }
                    }
                }
                let _ = tx.send(StreamEvent::ToolCallProgress(tool_calls.clone()));
            }
        }
        if repetition_stopped {
            break;
        }
    }

    let gen_tps = server_gen_tps
        .filter(|&v| v > 0.0)
        .unwrap_or_else(crate::server::launch::latest_server_gen_tps);

    if full_reasoning.is_empty() {
        extract_fallback_reasoning(&mut full_content, &mut full_reasoning);
    }
    full_content = strip_raw_thought_markers(&full_content);

    // Fallback for Qwen-family models emitting `<tool_call>{...}</tool_call>` in plain content
    // when llama-server's Jinja tool parser did not intercept them.
    if tool_calls.is_empty() && full_content.contains("<tool_call>") {
        let extracted = extract_xml_tool_calls(&mut full_content);
        if !extracted.is_empty() {
            tool_calls = extracted;
        }
    }

    if repetition_stopped {
        if !full_content.is_empty() {
            full_content.push_str("\n\n[Stopped: repetition loop detected in model output]");
        } else {
            full_reasoning.push_str("\n\n[Stopped: repetition loop detected in model reasoning]");
        }
    }

    let _ = tx.send(StreamEvent::Done {
        content: full_content,
        reasoning: (!full_reasoning.is_empty()).then_some(full_reasoning),
        tool_calls,
        gen_tps,
        prompt_tokens,
        completion_tokens,
    });
}

/// Exactly counts tokens for `content` using llama-server's `/tokenize` endpoint.
/// Returns the exact count calculated by the loaded model's compiled tokenizer.
pub fn count_tokens_exact(
    host: &str,
    port: u16,
    api_key: Option<&str>,
    content: &str,
) -> io::Result<usize> {
    if content.trim().is_empty() {
        return Ok(0);
    }
    if !crate::config::is_loopback_host(host) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing to connect to non-loopback host '{host}'"),
        ));
    }
    let url = format!(
        "http://{}:{port}/tokenize",
        crate::server::launch::format_host_for_url(host)
    );
    let body = json!({
        "content": content,
        "add_special": false,
    });
    let agent = crate::server::launch::local_http_agent(Duration::from_millis(600));
    let mut req = agent.post(&url);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.header("Authorization", &format!("Bearer {key}"));
    }
    let mut resp = req
        .send_json(&body)
        .map_err(|e| io::Error::other(format!("tokenize request failed: {e}")))?;
    let status = resp.status().as_u16();
    if status >= 400 {
        let raw = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(io::Error::other(format_http_error(status, &raw)));
    }
    let val: Value = resp
        .body_mut()
        .read_json()
        .map_err(|e| io::Error::other(e.to_string()))?;
    if let Some(tokens) = val.get("tokens").and_then(|t| t.as_array()) {
        Ok(tokens.len())
    } else {
        Err(io::Error::other("invalid tokenize response: missing tokens array"))
    }
}

/// Generates a short, contextual chat title (2–5 words) via the local `llama-server`
/// based on the opening user/assistant exchange.
pub fn generate_session_title(
    host: &str,
    port: u16,
    api_key: Option<&str>,
    user_msg: &str,
    assistant_msg: &str,
    supports_enable_thinking: bool,
) -> io::Result<String> {
    if !crate::config::is_loopback_host(host) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing to connect to non-loopback host '{host}'"),
        ));
    }
    let url = format!(
        "http://{}:{port}/v1/chat/completions",
        crate::server::launch::format_host_for_url(host)
    );

    let body = build_title_request_body(user_msg, assistant_msg, supports_enable_thinking);

    let agent = crate::server::launch::local_http_agent(Duration::from_secs(20));
    let mut req = agent.post(&url);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.header("Authorization", &format!("Bearer {key}"));
    }
    let mut resp = req
        .send_json(&body)
        .map_err(|e| io::Error::other(format!("title request failed: {e}")))?;
    let status = resp.status().as_u16();
    if status >= 400 {
        let raw = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(io::Error::other(format_http_error(status, &raw)));
    }
    let val: Value = resp
        .body_mut()
        .read_json()
        .map_err(|e| io::Error::other(e.to_string()))?;

    let raw = val
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .unwrap_or("");

    sanitize_generated_title(raw)
        .ok_or_else(|| io::Error::other("model returned empty session title"))
}

/// Extracts a readable error detail from llama-server's HTTP error payload.
pub fn format_http_error(status: u16, body: &str) -> String {
    let trimmed = body.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message").or(Some(e)))
            .and_then(|v| v.as_str())
        && !msg.trim().is_empty()
    {
        return format!("llama.cpp error ({status}): {}", msg.trim());
    }
    if trimmed.is_empty() {
        format!("llama.cpp error: http status: {status}")
    } else {
        format!("llama.cpp error ({status}): {}", truncate_chars(trimmed, 300))
    }
}

/// Summarizes older conversation turns into a compact checkpoint via llama-server.
pub fn summarize_for_compaction(
    host: &str,
    port: u16,
    api_key: Option<&str>,
    previous_summary: Option<&str>,
    transcript: &str,
    supports_enable_thinking: bool,
) -> io::Result<String> {
    if transcript.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "nothing to compact",
        ));
    }
    if !crate::config::is_loopback_host(host) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("refusing to connect to non-loopback host '{host}'"),
        ));
    }
    let url = format!(
        "http://{}:{port}/v1/chat/completions",
        crate::server::launch::format_host_for_url(host)
    );
    let body = build_compaction_request_body(
        previous_summary,
        transcript,
        supports_enable_thinking,
    );
    let agent = crate::server::launch::local_http_agent(Duration::from_secs(120));
    let mut req = agent.post(&url);
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.header("Authorization", &format!("Bearer {key}"));
    }
    let mut resp = req
        .send_json(&body)
        .map_err(|e| io::Error::other(format!("compaction request failed: {e}")))?;
    let status = resp.status().as_u16();
    if status >= 400 {
        let raw = resp.body_mut().read_to_string().unwrap_or_default();
        return Err(io::Error::other(format_http_error(status, &raw)));
    }
    let val: Value = resp
        .body_mut()
        .read_json()
        .map_err(|e| io::Error::other(e.to_string()))?;

    let mut content = val
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .unwrap_or("")
        .to_string();
    let mut discarded_reasoning = String::new();
    extract_fallback_reasoning(&mut content, &mut discarded_reasoning);
    content = strip_raw_thought_markers(&content).trim().to_string();
    if content.is_empty() {
        return Err(io::Error::other("model returned empty compaction summary"));
    }
    Ok(content)
}

fn build_compaction_request_body(
    previous_summary: Option<&str>,
    transcript: &str,
    supports_enable_thinking: bool,
) -> Value {
    let mut prompt = String::new();
    if let Some(prev) = previous_summary.map(str::trim).filter(|s| !s.is_empty()) {
        prompt.push_str("Previous summary:\n");
        prompt.push_str(prev);
        prompt.push_str("\n\nNewer dialogue turns to merge into the summary:\n");
    } else {
        prompt.push_str("Dialogue turns to summarize:\n");
    }
    prompt.push_str(transcript);
    prompt.push_str(
        "\n\nWrite a concise, factual working summary in the same language as the dialogue. \
         Preserve: user's goal, key decisions, exact file paths/commands/errors, completed changes, \
         and pending next steps. Omit filler, verbatim long logs, and speculation. Plain markdown bullets only.",
    );

    let chat_template_kwargs = if supports_enable_thinking {
        json!({ "enable_thinking": false, "reasoning_effort": "off" })
    } else {
        json!({ "reasoning_effort": "low" })
    };
    json!({
        "messages": [
            {
                "role": "system",
                "content": "You compress conversation history into dense, accurate working summaries so an AI coding assistant can continue seamlessly."
            },
            {
                "role": "user",
                "content": prompt
            }
        ],
        "stream": false,
        "temperature": 0.2,
        "max_tokens": 1024,
        "chat_template_kwargs": chat_template_kwargs
    })
}

pub fn sanitize_generated_title(raw: &str) -> Option<String> {
    let mut content = raw.to_string();
    let mut discarded_reasoning = String::new();
    extract_fallback_reasoning(&mut content, &mut discarded_reasoning);
    content = strip_raw_thought_markers(&content);

    let first_line = content
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())?;

    let mut cleaned = first_line
        .trim_start_matches(['#', '-', '*', '>', ' '])
        .trim();

    for prefix in [
        "Title:",
        "title:",
        "Название:",
        "название:",
        "Заголовок:",
        "заголовок:",
        "Тема:",
        "тема:",
    ] {
        if let Some(rest) = cleaned.strip_prefix(prefix) {
            cleaned = rest.trim();
            break;
        }
    }

    let cleaned = cleaned
        .trim_end_matches(['.', ':', ';', '!', '?'])
        .trim_matches(['"', '\'', '«', '»', '`', '*'])
        .trim_end_matches(['.', ':', ';', '!', '?'])
        .trim();

    let chars: Vec<char> = cleaned.chars().collect();
    if chars.len() < 2 {
        return None;
    }
    if chars.len() > 48 {
        Some(format!("{}...", chars[..45].iter().collect::<String>().trim_end()))
    } else {
        Some(cleaned.to_string())
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max_chars {
        s.to_string()
    } else {
        format!("{}...", chars[..max_chars].iter().collect::<String>())
    }
}

#[derive(Deserialize)]
struct SseChunk {
    #[serde(default)]
    choices: Vec<SseChoice>,
    timings: Option<SseTimings>,
    usage: Option<SseUsage>,
}

#[derive(Deserialize)]
struct SseChoice {
    delta: SseDelta,
}

#[derive(Deserialize)]
struct SseDelta {
    content: Option<String>,
    reasoning_content: Option<String>,
    reasoning: Option<String>,
    tool_calls: Option<Vec<SseToolCallDelta>>,
}

#[derive(Deserialize)]
struct SseToolCallDelta {
    index: Option<usize>,
    id: Option<String>,
    function: Option<SseFunctionDelta>,
}

#[derive(Deserialize)]
struct SseFunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct SseTimings {
    #[serde(default)]
    predicted_per_second: f64,
}

#[derive(Deserialize)]
struct SseUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

fn strip_raw_thought_markers(s: &str) -> String {
    s.replace("<|channel>thought\n", "")
        .replace("<|channel>thought", "")
        .replace("<|channel|>thought\n", "")
        .replace("<|channel|>thought", "")
        .replace("<channel|>", "")
        .replace("<|channel|>", "")
}

fn build_title_request_body(
    user_msg: &str,
    assistant_msg: &str,
    supports_enable_thinking: bool,
) -> Value {
    let user_snippet = truncate_chars(user_msg.trim(), 400);
    let assistant_snippet = truncate_chars(assistant_msg.trim(), 400);
    let prompt = format!(
        "User: {user_snippet}\nAssistant: {assistant_snippet}\n\nGenerate a very short chat title (2 to 5 words) in the same language as the User message. Reply with ONLY the title, no quotes, no markdown, no trailing punctuation."
    );
    let (max_tokens, chat_template_kwargs) = if supports_enable_thinking {
        // Explicitly set reasoning_effort="off" so servers launched with
        // `--reasoning-effort low|medium|high` do not trigger Jinja conflict
        // errors alongside `enable_thinking=false`.
        (32, json!({ "enable_thinking": false, "reasoning_effort": "off" }))
    } else {
        (256, json!({ "reasoning_effort": "low" }))
    };
    json!({
        "messages": [
            {
                "role": "system",
                "content": "You generate concise 2-5 word chat titles in the user's language. Output only the plain title text with no quotes, no prefixes, and no punctuation at the end."
            },
            {
                "role": "user",
                "content": prompt
            }
        ],
        "stream": false,
        "temperature": 0.3,
        "max_tokens": max_tokens,
        "chat_template_kwargs": chat_template_kwargs
    })
}

fn apply_reasoning_request_fields(
    body: &mut Value,
    reasoning_effort: &str,
    supports_enable_thinking: bool,
) {
    if reasoning_effort == "off" {
        if supports_enable_thinking {
            body["chat_template_kwargs"] =
                json!({ "enable_thinking": false, "reasoning_effort": "off" });
        } else {
            body["chat_template_kwargs"] = json!({ "reasoning_effort": "low" });
        }
    } else {
        body["reasoning_effort"] = Value::String(reasoning_effort.to_string());
        if supports_enable_thinking {
            body["chat_template_kwargs"] = json!({ "enable_thinking": true });
        } else {
            body["chat_template_kwargs"] = json!({ "reasoning_effort": reasoning_effort });
        }
    }
}

fn extract_fallback_reasoning(content: &mut String, reasoning: &mut String) {
    if !reasoning.is_empty() {
        return;
    }
    let gemma_starts = ["<|channel>thought", "<|channel|>thought"];
    for start_pat in gemma_starts {
        if let Some(start_idx) = content.find(start_pat) {
            let after_start = &content[start_idx + start_pat.len()..];
            let gemma_ends = ["<channel|>", "<|channel|>"];
            for end_pat in gemma_ends {
                if let Some(end_rel) = after_start.find(end_pat) {
                    let thought_text = after_start[..end_rel].trim();
                    let rem = format!(
                        "{}{}",
                        content[..start_idx].trim_end(),
                        after_start[end_rel + end_pat.len()..].trim_start()
                    );
                    *reasoning = thought_text.to_string();
                    *content = rem.trim().to_string();
                    return;
                }
            }
        }
    }
    if let Some(start_idx) = content.find("<think>") {
        let after_start = &content[start_idx + "<think>".len()..];
        if let Some(end_rel) = after_start.find("</think>") {
            let thought_text = after_start[..end_rel].trim();
            let rem = format!(
                "{}{}",
                content[..start_idx].trim_end(),
                after_start[end_rel + "</think>".len()..].trim_start()
            );
            *reasoning = thought_text.to_string();
            *content = rem.trim().to_string();
        }
    }
}

/// Detects degenerate repetition loops at the tail of a live token stream
/// (e.g., the same 24..160-byte phrase repeating 5+ consecutive times).
pub fn detect_stream_repetition(text: &str) -> bool {
    const MIN_LEN: usize = 200;
    const MIN_PERIOD: usize = 24;
    const MAX_PERIOD: usize = 160;
    const MIN_REPEATS: usize = 5;

    let bytes = text.as_bytes();
    if bytes.len() < MIN_LEN {
        return false;
    }

    let max_p = MAX_PERIOD.min(bytes.len() / MIN_REPEATS);
    for period in MIN_PERIOD..=max_p {
        let tail_start = bytes.len() - period;
        let pat = &bytes[tail_start..];
        // Ignore whitespace-only or single-character padding (like "--------")
        if pat.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let first_non_ws = pat.iter().copied().find(|b| !b.is_ascii_whitespace());
        if let Some(ch) = first_non_ws
            && pat.iter().all(|&b| b == ch || b.is_ascii_whitespace())
        {
            continue;
        }

        let mut repeats = 1usize;
        let mut cursor = tail_start;
        while cursor >= period && &bytes[cursor - period..cursor] == pat {
            repeats += 1;
            cursor -= period;
            if repeats >= MIN_REPEATS {
                return true;
            }
        }
    }
    false
}

/// Extracts Qwen-style `<tool_call>{"name": "...", "arguments": {...}}</tool_call>` blocks
/// from plain assistant text if the server's chat template parser missed them.
pub fn extract_xml_tool_calls(content: &mut String) -> Vec<ToolCallItem> {
    const OPEN: &str = "<tool_call>";
    const CLOSE: &str = "</tool_call>";

    let mut calls = Vec::new();
    let mut cleaned = String::with_capacity(content.len());
    let mut rest = content.as_str();

    while let Some(start) = rest.find(OPEN) {
        cleaned.push_str(&rest[..start]);
        let after_open = &rest[start + OPEN.len()..];
        let Some(end) = after_open.find(CLOSE) else {
            // Unclosed tag: keep remaining text intact
            cleaned.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let inner = after_open[..end].trim();
        if let Ok(val) = serde_json::from_str::<Value>(inner)
            && let Some(name) = val.get("name").and_then(|v| v.as_str())
            && !name.trim().is_empty()
        {
            let args_str = match val.get("arguments") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => "{}".to_string(),
            };
            let idx = calls.len();
            calls.push(ToolCallItem {
                id: format!("xml_call_{idx}_{name}"),
                name: name.trim().to_string(),
                arguments: args_str,
            });
        } else {
            // Not valid JSON tool call — keep original block untouched
            cleaned.push_str(&rest[start..start + OPEN.len() + end + CLOSE.len()]);
        }
        rest = &after_open[end + CLOSE.len()..];
    }
    cleaned.push_str(rest);

    if !calls.is_empty() {
        *content = cleaned.trim().to_string();
    }
    calls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_gemma_channel_reasoning() {
        let mut content = "<|channel>thought\nLet me plan this step by step.\n<channel|>\nHere is the answer.".to_string();
        let mut reasoning = String::new();
        extract_fallback_reasoning(&mut content, &mut reasoning);
        assert_eq!(reasoning, "Let me plan this step by step.");
        assert_eq!(content, "Here is the answer.");
    }

    #[test]
    fn extracts_think_tag_reasoning() {
        let mut content = "<think>\nDeep thinking here.\n</think>\nFinal response.".to_string();
        let mut reasoning = String::new();
        extract_fallback_reasoning(&mut content, &mut reasoning);
        assert_eq!(reasoning, "Deep thinking here.");
        assert_eq!(content, "Final response.");
    }

    #[test]
    fn skips_extraction_when_reasoning_already_present() {
        let mut content = "<think>fake</think>real content".to_string();
        let mut reasoning = "pre-existing reasoning".to_string();
        extract_fallback_reasoning(&mut content, &mut reasoning);
        assert_eq!(reasoning, "pre-existing reasoning");
        assert_eq!(content, "<think>fake</think>real content");
    }

    #[test]
    fn sets_enable_thinking_kwargs_based_on_reasoning_effort() {
        let mut off_body = json!({});
        apply_reasoning_request_fields(&mut off_body, "off", true);
        assert!(off_body.get("reasoning_effort").is_none());
        assert_eq!(off_body["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(off_body["chat_template_kwargs"]["reasoning_effort"], "off");

        let mut high_body = json!({});
        apply_reasoning_request_fields(&mut high_body, "high", true);
        assert_eq!(high_body["reasoning_effort"], "high");
        assert_eq!(high_body["chat_template_kwargs"]["enable_thinking"], true);

        let mut muse_body = json!({});
        apply_reasoning_request_fields(&mut muse_body, "xhigh", false);
        assert_eq!(muse_body["reasoning_effort"], "xhigh");
        assert_eq!(muse_body["chat_template_kwargs"]["reasoning_effort"], "xhigh");
        assert!(muse_body["chat_template_kwargs"].get("enable_thinking").is_none());

        let mut muse_off = json!({});
        apply_reasoning_request_fields(&mut muse_off, "off", false);
        assert_eq!(muse_off["chat_template_kwargs"]["reasoning_effort"], "low");
        assert!(muse_off["chat_template_kwargs"].get("enable_thinking").is_none());
    }

    #[test]
    fn builds_title_request_for_enable_thinking_and_reasoning_effort_models() {
        let qwen_body = build_title_request_body("hello", "world", true);
        assert_eq!(qwen_body["max_tokens"], 32);
        assert_eq!(qwen_body["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(qwen_body["chat_template_kwargs"]["reasoning_effort"], "off");

        let muse_body = build_title_request_body("hello", "world", false);
        assert_eq!(muse_body["max_tokens"], 256);
        assert_eq!(muse_body["chat_template_kwargs"]["reasoning_effort"], "low");
        assert!(muse_body["chat_template_kwargs"].get("enable_thinking").is_none());
    }

    #[test]
    fn refuses_non_loopback_host_for_chat_and_tokenize() {
        let err = count_tokens_exact("192.168.1.5", 8089, Some("k"), "hello").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);

        let stream = spawn_chat_stream(
            "0.0.0.0".to_string(),
            8089,
            Some("k".to_string()),
            Vec::new(),
            ModelSettings::default(),
            None,
            true,
        );
        let ev = stream.rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(ev, StreamEvent::Error(msg) if msg.contains("non-loopback")));
    }

    #[test]
    fn sanitizes_generated_session_titles() {
        assert_eq!(
            sanitize_generated_title("«Настройка Rust проекта».").as_deref(),
            Some("Настройка Rust проекта")
        );
        assert_eq!(
            sanitize_generated_title("<think>hmm</think>\nНазвание: \"Отладка скролла\"!")
                .as_deref(),
            Some("Отладка скролла")
        );
        assert_eq!(
            sanitize_generated_title("<|channel>thought\nplan\n<channel|>\n# Fix GPU VRAM")
                .as_deref(),
            Some("Fix GPU VRAM")
        );
        assert_eq!(sanitize_generated_title("   "), None);
        assert_eq!(sanitize_generated_title("a"), None);
        let long = "Very long generated session title that exceeds the forty eight character limit by quite a bit";
        let sanitized = sanitize_generated_title(long).unwrap();
        assert!(sanitized.ends_with("..."));
        assert!(sanitized.chars().count() <= 48);
    }

    #[test]
    fn detects_stream_repetition_without_false_positives() {
        let normal = "fn alpha() { println!(\"one\"); }\nfn beta() { println!(\"two\"); }\n".repeat(3);
        assert!(!detect_stream_repetition(&normal));

        let separator = "-".repeat(400);
        assert!(!detect_stream_repetition(&separator));

        let looped = format!(
            "Thinking about the fix...\n{}",
            "I should check the file again before editing.\n".repeat(6)
        );
        assert!(detect_stream_repetition(&looped));
    }

    #[test]
    fn extracts_qwen_xml_tool_calls_from_content() {
        let mut content = concat!(
            "Let me read the file.\n",
            "<tool_call>\n",
            r#"{"name": "read_file", "arguments": {"path": "src/main.rs", "start_line": 1}}"#,
            "\n</tool_call>\n",
        )
        .to_string();
        let calls = extract_xml_tool_calls(&mut content);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "read_file");
        assert!(calls[0].arguments.contains("src/main.rs"));
        assert_eq!(content, "Let me read the file.");
    }

    #[test]
    fn formats_llama_server_http_json_error_body() {
        let json_body = r#"{"error":{"code":400,"message":"request (98938 tokens) exceeds the available context size (90112 tokens), try increasing it","type":"exceed_context_size_error"}}"#;
        let msg = format_http_error(400, json_body);
        assert!(msg.contains("400"));
        assert!(msg.contains("exceeds the available context size"));
        assert!(crate::chat::engine::is_context_overflow_error(&msg));

        let plain = format_http_error(500, "internal failure");
        assert_eq!(plain, "llama.cpp error (500): internal failure");
        assert_eq!(format_http_error(400, ""), "llama.cpp error: http status: 400");
    }

    #[test]
    fn builds_compaction_request_body_without_thinking_conflict() {
        let qwen = build_compaction_request_body(Some("prev"), "User: hi", true);
        assert_eq!(qwen["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(qwen["chat_template_kwargs"]["reasoning_effort"], "off");
        assert!(qwen["messages"][1]["content"].as_str().unwrap().contains("Previous summary:"));

        let muse = build_compaction_request_body(None, "User: hi", false);
        assert_eq!(muse["chat_template_kwargs"]["reasoning_effort"], "low");
        assert!(muse["chat_template_kwargs"].get("enable_thinking").is_none());
    }
}
