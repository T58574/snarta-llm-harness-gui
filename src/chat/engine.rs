use crate::chat::client::{StreamEvent, ToolCallItem, spawn_chat_stream};
use crate::chat::prompt::estimate_tokens;
use crate::chat::session::{ChatTurn, ToolTrace, TurnStep};
use crate::config::ModelSettings;
use crate::tools::{self, ToolLoopGuard};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

/// Configuration for driving an autonomous agent turn.
#[derive(Debug, Clone)]
pub struct AgentConfig {
    pub host: String,
    pub port: u16,
    pub api_key: Option<String>,
    pub settings: ModelSettings,
    pub cwd: PathBuf,
    pub life_dir: PathBuf,
    pub max_read_file_bytes: u64,
    pub max_tool_steps: u32,
    pub max_ctx_tokens: u32,
    pub supports_enable_thinking: bool,
}

/// Events emitted during autonomous multi-step agent reasoning and tool execution.
#[derive(Debug, Clone)]
pub enum AgentEvent {
    StepStarted {
        step_idx: usize,
    },
    ContentDelta {
        step_idx: usize,
        delta: String,
    },
    ReasoningDelta {
        step_idx: usize,
        delta: String,
    },
    ToolStarted {
        step_idx: usize,
        call_idx: usize,
        name: String,
        arguments: String,
    },
    ToolFinished {
        step_idx: usize,
        call_idx: usize,
        name: String,
        arguments: String,
        output: String,
    },
    MemoryNotice(String),
    CwdChanged(PathBuf),
    UsageUpdate {
        prompt_tokens: Option<u32>,
        completion_tokens: Option<u32>,
        gen_tps: f64,
    },
    TurnComplete {
        turn: ChatTurn,
        gen_tps: f64,
        prompt_tokens: Option<u32>,
        completion_tokens: Option<u32>,
    },
    Cancelled {
        partial_turn: Option<ChatTurn>,
    },
    Error(String),
}

/// Handle to an in-flight autonomous agent execution loop.
pub struct ActiveAgentStream {
    pub rx: Receiver<AgentEvent>,
    pub cancel: Arc<AtomicBool>,
}

impl ActiveAgentStream {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }
}

/// Spawns an autonomous agent execution loop in a background thread.
///
/// Encapsulates SSE stream reading, incremental token streaming, tool
/// execution, tool loop recursion protection, working directory tracking,
/// memory notification, and multi-turn prompt continuation behind a clean seam.
pub fn spawn_agent_turn(config: AgentConfig, initial_messages: Vec<Value>) -> ActiveAgentStream {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel);

    thread::spawn(move || {
        run_agent_loop(config, initial_messages, tx, cancel_clone);
    });

    ActiveAgentStream { rx, cancel }
}

fn run_agent_loop(
    mut config: AgentConfig,
    mut messages: Vec<Value>,
    tx: Sender<AgentEvent>,
    cancel: Arc<AtomicBool>,
) {
    let mut tool_guard = ToolLoopGuard::default();
    let mut accumulated_content = String::new();
    let mut accumulated_reasoning = String::new();
    let mut tool_traces: Vec<ToolTrace> = Vec::new();
    let mut steps: Vec<TurnStep> = Vec::new();
    let mut last_gen_tps = 0.0;
    let mut last_prompt_tokens = None;
    let mut last_completion_tokens = None;
    let mut overflow_retries: u8 = 0;
    let mut empty_response_retries: u8 = 0;
    let mut consecutive_read_only_calls: u32 = 0;

    loop {
        if cancel.load(Ordering::SeqCst) {
            let partial = build_partial_turn(
                &accumulated_content,
                &accumulated_reasoning,
                tool_traces,
                steps,
                last_gen_tps,
                last_completion_tokens,
            );
            let _ = tx.send(AgentEvent::Cancelled {
                partial_turn: partial,
            });
            return;
        }

        // Proactive in-turn context pruning: keep recent tool outputs intact while
        // compressing older bulky tool outputs before the KV cache fills up.
        if config.max_ctx_tokens > 0 {
            let est_tokens = estimate_messages_tokens(&messages)
                .max(last_prompt_tokens.unwrap_or(0));
            let soft_threshold = (config.max_ctx_tokens as f64 * 0.72) as u32;
            let hard_threshold = (config.max_ctx_tokens as f64 * 0.88) as u32;
            let reclaimed = if est_tokens >= hard_threshold {
                prune_old_tool_results(&mut messages, 4, 300, true)
            } else if est_tokens >= soft_threshold {
                prune_old_tool_results(&mut messages, 6, 600, false)
            } else {
                0
            };
            if reclaimed > 0 {
                // Clear stale pre-prune prompt token peak so we don't keep pruning on every step.
                last_prompt_tokens = None;
            }

            // Hard pre-flight clamp: even a single fresh massive tool output must not
            // exceed the model's context window (leaving room for the model's reply).
            let reply_reserve = config.settings.max_tokens.min(config.max_ctx_tokens / 3);
            let prompt_budget = config.max_ctx_tokens.saturating_sub(reply_reserve).max(1024);
            let single_tool_cap_bytes = (config.max_ctx_tokens as usize).clamp(8_192, 49_152);
            let clamped = clamp_oversized_tool_results(
                &mut messages,
                prompt_budget,
                single_tool_cap_bytes,
                1_200,
            );
            if clamped > 0 {
                last_prompt_tokens = None;
            }
        }

        let step_idx = steps.len();
        steps.push(TurnStep::default());
        let _ = tx.send(AgentEvent::StepStarted { step_idx });

        let tools = if config.max_tool_steps > 0 && tool_guard.steps >= config.max_tool_steps {
            None
        } else {
            Some(tools::active_tool_definitions_json())
        };

        let stream = spawn_chat_stream(
            config.host.clone(),
            config.port,
            config.api_key.clone(),
            messages.clone(),
            config.settings.clone(),
            tools,
            config.supports_enable_thinking,
        );

        let mut step_content = String::new();
        let mut step_reasoning = String::new();
        let mut step_tool_calls: Vec<ToolCallItem> = Vec::new();
        let mut stream_cancelled = false;
        let mut stream_error = None;

        while let Ok(event) = stream.rx.recv() {
            if cancel.load(Ordering::SeqCst) {
                stream.cancel();
                stream_cancelled = true;
                break;
            }

            match event {
                StreamEvent::ContentDelta(delta) => {
                    step_content.push_str(&delta);
                    steps[step_idx].content.push_str(&delta);
                    let _ = tx.send(AgentEvent::ContentDelta { step_idx, delta });
                }
                StreamEvent::ReasoningDelta(delta) => {
                    step_reasoning.push_str(&delta);
                    let r = steps[step_idx].reasoning.get_or_insert_with(String::new);
                    r.push_str(&delta);
                    let _ = tx.send(AgentEvent::ReasoningDelta { step_idx, delta });
                }
                StreamEvent::ToolCallProgress(calls) => {
                    for (call_idx, call) in calls.into_iter().enumerate() {
                        while steps[step_idx].tool_calls.len() <= call_idx {
                            steps[step_idx].tool_calls.push(ToolTrace {
                                name: String::new(),
                                arguments: String::new(),
                                output: "Running...".to_string(),
                            });
                        }
                        steps[step_idx].tool_calls[call_idx].name = call.name.clone();
                        steps[step_idx].tool_calls[call_idx].arguments = call.arguments.clone();
                        let _ = tx.send(AgentEvent::ToolStarted {
                            step_idx,
                            call_idx,
                            name: call.name,
                            arguments: call.arguments,
                        });
                    }
                }
                StreamEvent::Done {
                    content,
                    reasoning,
                    tool_calls,
                    gen_tps,
                    prompt_tokens,
                    completion_tokens,
                } => {
                    last_gen_tps = gen_tps;
                    last_prompt_tokens = prompt_tokens;
                    last_completion_tokens = completion_tokens;
                    let _ = tx.send(AgentEvent::UsageUpdate {
                        prompt_tokens,
                        completion_tokens,
                        gen_tps,
                    });

                    if !content.is_empty() {
                        step_content = content;
                    }
                    if let Some(r) = reasoning {
                        step_reasoning = r;
                    }
                    step_tool_calls = tool_calls;
                    break;
                }
                StreamEvent::Cancelled {
                    partial_content,
                    partial_reasoning,
                } => {
                    if !partial_content.is_empty() {
                        step_content = partial_content;
                    }
                    if let Some(r) = partial_reasoning {
                        step_reasoning = r;
                    }
                    stream_cancelled = true;
                    break;
                }
                StreamEvent::Error(err) => {
                    stream_error = Some(err);
                    break;
                }
            }
        }

        steps[step_idx].content = step_content.clone();
        steps[step_idx].reasoning = (!step_reasoning.trim().is_empty()).then(|| step_reasoning.clone());

        if stream_cancelled || cancel.load(Ordering::SeqCst) {
            if !step_content.trim().is_empty() {
                if !accumulated_content.is_empty() {
                    accumulated_content.push_str("\n\n");
                }
                accumulated_content.push_str(step_content.trim());
            }
            append_reasoning(&mut accumulated_reasoning, &step_reasoning);
            let partial = build_partial_turn(
                &accumulated_content,
                &accumulated_reasoning,
                tool_traces,
                steps,
                last_gen_tps,
                last_completion_tokens,
            );
            let _ = tx.send(AgentEvent::Cancelled {
                partial_turn: partial,
            });
            return;
        }

        if let Some(err) = stream_error {
            // Emergency overflow recovery: prune old tool outputs and, if still over budget
            // (e.g. the newest tool output itself caused the spike), clamp even recent tool
            // messages via head+tail truncation before aborting the turn.
            if is_context_overflow_error(&err) && overflow_retries < 2 {
                let mut reclaimed = prune_old_tool_results(&mut messages, 1, 120, true);
                let emergency_cap = if overflow_retries == 0 { 6_000 } else { 2_000 };
                let target_budget = if config.max_ctx_tokens > 0 {
                    config
                        .max_ctx_tokens
                        .saturating_mul(if overflow_retries == 0 { 75 } else { 55 })
                        / 100
                } else {
                    0
                };
                reclaimed += clamp_oversized_tool_results(
                    &mut messages,
                    target_budget,
                    emergency_cap,
                    if overflow_retries == 0 { 800 } else { 300 },
                );
                if reclaimed > 0 {
                    last_prompt_tokens = None;
                    overflow_retries += 1;
                    steps.pop();
                    continue;
                }
            }
            let _ = tx.send(AgentEvent::Error(err));
            return;
        }

        append_reasoning(&mut accumulated_reasoning, &step_reasoning);

        if step_tool_calls.is_empty() {
            // Guard against local models emitting an empty final response right after tool calls.
            if step_content.trim().is_empty()
                && !tool_traces.is_empty()
                && empty_response_retries < 1
            {
                empty_response_retries += 1;
                steps.pop();
                messages.push(serde_json::json!({
                    "role": "user",
                    "content": "Continue and provide your final answer or the next tool call.",
                }));
                continue;
            }

            // Model finished generation with a final response
            if !step_content.trim().is_empty() {
                if !accumulated_content.is_empty() {
                    accumulated_content.push_str("\n\n");
                }
                accumulated_content.push_str(step_content.trim());
            }
            // Prune empty steps
            steps.retain(|s| {
                s.reasoning.is_some() || !s.content.trim().is_empty() || !s.tool_calls.is_empty()
            });
            let turn = ChatTurn {
                role: "assistant".to_string(),
                content: accumulated_content,
                reasoning: if accumulated_reasoning.is_empty() {
                    None
                } else {
                    Some(accumulated_reasoning)
                },
                gen_tps: (last_gen_tps > 0.0).then_some(last_gen_tps),
                duration_secs: None,
                tokens: last_completion_tokens,
                image: None,
                images: Vec::new(),
                tool_traces,
                steps,
            };
            let _ = tx.send(AgentEvent::TurnComplete {
                turn,
                gen_tps: last_gen_tps,
                prompt_tokens: last_prompt_tokens,
                completion_tokens: last_completion_tokens,
            });
            return;
        }

        // Multi-turn tool execution step
        if !step_content.trim().is_empty() {
            if !accumulated_content.is_empty() {
                accumulated_content.push_str("\n\n");
            }
            accumulated_content.push_str(step_content.trim());
        }

        let mut tc_json = Vec::new();
        let mut results = Vec::new();
        let mut extra_user_imgs = Vec::new();

        for (call_idx, tc) in step_tool_calls.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                for (rem_idx, rem_tc) in step_tool_calls.iter().enumerate().skip(call_idx) {
                    if rem_idx < steps[step_idx].tool_calls.len() {
                        steps[step_idx].tool_calls[rem_idx].output = "Cancelled".to_string();
                    }
                    let _ = tx.send(AgentEvent::ToolFinished {
                        step_idx,
                        call_idx: rem_idx,
                        name: rem_tc.name.clone(),
                        arguments: rem_tc.arguments.clone(),
                        output: "Cancelled".to_string(),
                    });
                }
                let partial = build_partial_turn(
                    &accumulated_content,
                    &accumulated_reasoning,
                    tool_traces,
                    steps,
                    last_gen_tps,
                    last_completion_tokens,
                );
                let _ = tx.send(AgentEvent::Cancelled { partial_turn: partial });
                return;
            }

            let call_id = if tc.id.trim().is_empty() {
                format!("call_{step_idx}_{call_idx}_{}", tc.name)
            } else {
                tc.id.clone()
            };

            let safe_args_for_server = tools::sanitize_tool_arguments_for_server(&tc.arguments);
            let fn_call = serde_json::json!({
                "name": tc.name,
                "arguments": safe_args_for_server,
            });

            while steps[step_idx].tool_calls.len() <= call_idx {
                steps[step_idx].tool_calls.push(ToolTrace {
                    name: tc.name.clone(),
                    arguments: tc.arguments.clone(),
                    output: "Running...".to_string(),
                });
            }

            if let Err(r) = tool_guard.allow_call(&tc.name, &tc.arguments, config.max_tool_steps) {
                let err_out = format!("ERROR: {r}");
                steps[step_idx].tool_calls[call_idx].name = tc.name.clone();
                steps[step_idx].tool_calls[call_idx].arguments = tc.arguments.clone();
                steps[step_idx].tool_calls[call_idx].output = err_out.clone();
                tool_traces.push(steps[step_idx].tool_calls[call_idx].clone());

                tc_json.push(serde_json::json!({
                    "id": call_id,
                    "type": "function",
                    "function": fn_call,
                }));
                results.push(serde_json::json!({
                    "role": "tool",
                    "tool_call_id": call_id,
                    "name": tc.name,
                    "content": err_out.clone(),
                }));
                let _ = tx.send(AgentEvent::ToolFinished {
                    step_idx,
                    call_idx,
                    name: tc.name.clone(),
                    arguments: tc.arguments.clone(),
                    output: err_out,
                });
                for (rem_idx, rem_tc) in step_tool_calls.iter().enumerate().skip(call_idx + 1) {
                    let skip_out = "Skipped (loop guard triggered)".to_string();
                    while steps[step_idx].tool_calls.len() <= rem_idx {
                        steps[step_idx].tool_calls.push(ToolTrace {
                            name: rem_tc.name.clone(),
                            arguments: rem_tc.arguments.clone(),
                            output: skip_out.clone(),
                        });
                    }
                    steps[step_idx].tool_calls[rem_idx].output = skip_out.clone();
                    let _ = tx.send(AgentEvent::ToolFinished {
                        step_idx,
                        call_idx: rem_idx,
                        name: rem_tc.name.clone(),
                        arguments: rem_tc.arguments.clone(),
                        output: skip_out,
                    });
                }
                break;
            }

            let out = tools::execute_tool_call(
                &config.cwd,
                &config.life_dir,
                tc,
                config.max_read_file_bytes,
            );
            tool_guard.record_outcome(&tc.name, out.output.starts_with("Error:"));

            if let Some(fact) = out.mem_added {
                let _ = tx.send(AgentEvent::MemoryNotice(fact));
            }

            if let Some(new_cwd) = out.new_cwd {
                config.cwd = new_cwd.clone();
                let _ = tx.send(AgentEvent::CwdChanged(new_cwd));
            }

            if let Some(img_path) = out.viewed_image
                && let Ok(img) = crate::vision::load_image_file(&img_path)
            {
                let img_val = serde_json::json!({ "url": img.data_url() });
                extra_user_imgs.push(serde_json::json!({
                    "role": "user",
                    "content": [
                        { "type": "text", "text": format!("Image from tool ({}):", img.file_name) },
                        { "type": "image_url", "image_url": img_val }
                    ]
                }));
            }

            steps[step_idx].tool_calls[call_idx] = ToolTrace {
                name: tc.name.clone(),
                arguments: tc.arguments.clone(),
                output: out.output.clone(),
            };
            tool_traces.push(steps[step_idx].tool_calls[call_idx].clone());

            let _ = tx.send(AgentEvent::ToolFinished {
                step_idx,
                call_idx,
                name: tc.name.clone(),
                arguments: tc.arguments.clone(),
                output: out.output.clone(),
            });

            tc_json.push(serde_json::json!({
                "id": call_id,
                "type": "function",
                "function": fn_call,
            }));
            let mut content_for_model = out.output;
            if matches!(
                tc.name.as_str(),
                "read_file" | "grep_files" | "glob_files" | "list_files"
            ) {
                consecutive_read_only_calls = consecutive_read_only_calls.saturating_add(1);
            } else if matches!(
                tc.name.as_str(),
                "edit_file"
                    | "write_file"
                    | "delete_file"
                    | "exec"
                    | "shell_start"
                    | "write_note"
                    | "remember"
            ) {
                consecutive_read_only_calls = 0;
            }

            if call_idx + 1 == step_tool_calls.len() {
                let mut added_limit_stop = false;
                if config.max_tool_steps > 0 {
                    let remaining = config.max_tool_steps.saturating_sub(tool_guard.steps);
                    if remaining == 0 {
                        content_for_model.push_str(
                            "\n\n[System note: Tool step limit reached. Tools are now disabled for this turn. Do NOT output <tool_call> tags; summarize your findings and current status for the user.]",
                        );
                        added_limit_stop = true;
                    } else if config.max_tool_steps >= 4 && (remaining == 2 || remaining == 1) {
                        content_for_model.push_str(&format!(
                            "\n\n[System note: {remaining} tool step(s) remaining in this turn — wrap up edits and verify your work.]"
                        ));
                    }
                }
                if !added_limit_stop
                    && consecutive_read_only_calls >= 12
                    && (consecutive_read_only_calls - 12).is_multiple_of(6)
                {
                    content_for_model.push_str(&format!(
                        "\n\n[System note: You have made {consecutive_read_only_calls} consecutive read/search calls without editing or answering. Synthesize what you found and either apply a change or reply to the user.]"
                    ));
                }
            }
            results.push(serde_json::json!({
                "role": "tool",
                "tool_call_id": call_id,
                "name": tc.name,
                "content": content_for_model,
            }));
        }

        messages.push(serde_json::json!({
            "role": "assistant",
            "content": step_content,
            "tool_calls": tc_json,
        }));
        messages.extend(results);
        messages.extend(extra_user_imgs);
    }
}

fn estimate_messages_tokens(messages: &[Value]) -> u32 {
    messages
        .iter()
        .map(|m| {
            let mut tok = 8u32;
            if let Some(c) = m.get("content").and_then(|v| v.as_str()) {
                tok = tok.saturating_add(estimate_tokens(c));
            } else if let Some(arr) = m.get("content").and_then(|v| v.as_array()) {
                for part in arr {
                    if let Some(t) = part.get("text").and_then(|v| v.as_str()) {
                        tok = tok.saturating_add(estimate_tokens(t));
                    } else if part.get("image_url").is_some() {
                        tok = tok.saturating_add(800);
                    }
                }
            }
            if let Some(tcs) = m.get("tool_calls").and_then(|v| v.as_array()) {
                for tc in tcs {
                    if let Some(args) = tc
                        .get("function")
                        .and_then(|f| f.get("arguments"))
                        .and_then(|a| a.as_str())
                    {
                        tok = tok.saturating_add(estimate_tokens(args));
                    }
                }
            }
            tok
        })
        .sum()
}

/// Replaces older bulky `role: "tool"` message bodies with compact one-line placeholders
/// while keeping the most recent `keep_recent_tool_msgs` tool outputs untouched.
/// Returns total bytes reclaimed.
pub fn prune_old_tool_results(
    messages: &mut [Value],
    keep_recent_tool_msgs: usize,
    min_chars_to_prune: usize,
    prune_errors: bool,
) -> usize {
    let tool_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            (m.get("role").and_then(|r| r.as_str()) == Some("tool")).then_some(i)
        })
        .collect();

    if tool_indices.len() <= keep_recent_tool_msgs {
        return 0;
    }

    let cutoff = tool_indices.len() - keep_recent_tool_msgs;
    let mut reclaimed = 0usize;

    for &idx in &tool_indices[..cutoff] {
        let Some(content) = messages[idx].get("content").and_then(|c| c.as_str()) else {
            continue;
        };
        if content.len() < min_chars_to_prune || content.starts_with("[Pruned ") {
            continue;
        }
        if !prune_errors && (content.starts_with("Error:") || content.starts_with("ERROR:")) {
            continue;
        }

        let tool_name = messages[idx]
            .get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("tool");
        let line_count = content.lines().count();
        let first_line: String = content
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .chars()
            .take(80)
            .collect();
        let placeholder = format!(
            "[Pruned {tool_name} output ({} bytes, {line_count} lines). Preview: \"{first_line}\". Already read; do not re-read.]",
            content.len()
        );
        if placeholder.len() < content.len() {
            reclaimed += content.len() - placeholder.len();
            if let Some(obj) = messages[idx].as_object_mut() {
                obj.insert("content".to_string(), Value::String(placeholder));
            }
        }
    }

    reclaimed
}

/// Clamps oversized `role: "tool"` messages (including the newest ones) using
/// head+tail truncation so a single bulky output cannot blow past the context window.
/// If total estimated tokens still exceed `prompt_budget` (when > 0), shrinks tool
/// messages from oldest to newest down to `min_floor_bytes`.
/// Returns total bytes reclaimed.
pub fn clamp_oversized_tool_results(
    messages: &mut [Value],
    prompt_budget: u32,
    max_single_tool_bytes: usize,
    min_floor_bytes: usize,
) -> usize {
    let tool_indices: Vec<usize> = messages
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            (m.get("role").and_then(|r| r.as_str()) == Some("tool")).then_some(i)
        })
        .collect();

    if tool_indices.is_empty() {
        return 0;
    }

    let mut reclaimed = 0usize;

    // Pass 1: clamp any single tool output exceeding `max_single_tool_bytes`.
    for &idx in &tool_indices {
        let Some(content) = messages[idx].get("content").and_then(|c| c.as_str()) else {
            continue;
        };
        if content.len() <= max_single_tool_bytes {
            continue;
        }
        let truncated = crate::tools::shell::truncate_head_tail(content, max_single_tool_bytes);
        if truncated.len() < content.len() {
            reclaimed += content.len() - truncated.len();
            if let Some(obj) = messages[idx].as_object_mut() {
                obj.insert("content".to_string(), Value::String(truncated));
            }
        }
    }

    // Pass 2: if still over prompt budget, shrink tool messages oldest -> newest.
    if prompt_budget > 0 {
        for &idx in &tool_indices {
            let current_tok = estimate_messages_tokens(messages);
            if current_tok <= prompt_budget {
                break;
            }
            let Some(content) = messages[idx].get("content").and_then(|c| c.as_str()) else {
                continue;
            };
            if content.len() <= min_floor_bytes {
                continue;
            }
            let excess_tokens = current_tok.saturating_sub(prompt_budget) as usize;
            let excess_bytes = excess_tokens.saturating_mul(3);
            let target_bytes = content.len().saturating_sub(excess_bytes).max(min_floor_bytes);
            if target_bytes >= content.len() {
                continue;
            }
            let truncated = crate::tools::shell::truncate_head_tail(content, target_bytes);
            if truncated.len() < content.len() {
                reclaimed += content.len() - truncated.len();
                if let Some(obj) = messages[idx].as_object_mut() {
                    obj.insert("content".to_string(), Value::String(truncated));
                }
            }
        }
    }

    reclaimed
}

pub fn is_context_overflow_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("exceed")
        || lower.contains("context")
        || lower.contains("n_ctx")
        || lower.contains("too long")
        || lower.contains("maximum context")
}

fn append_reasoning(target: &mut String, delta: &str) {
    let trimmed = delta.trim();
    if trimmed.is_empty() {
        return;
    }
    if !target.contains(trimmed) {
        if !target.is_empty() {
            target.push_str("\n\n");
        }
        target.push_str(trimmed);
    }
}

fn build_partial_turn(
    content: &str,
    reasoning: &str,
    tool_traces: Vec<ToolTrace>,
    mut steps: Vec<TurnStep>,
    gen_tps: f64,
    tokens: Option<u32>,
) -> Option<ChatTurn> {
    steps.retain(|s| {
        s.reasoning.is_some() || !s.content.trim().is_empty() || !s.tool_calls.is_empty()
    });
    if content.is_empty() && reasoning.is_empty() && tool_traces.is_empty() && steps.is_empty() {
        None
    } else {
        Some(ChatTurn {
            role: "assistant".to_string(),
            content: content.to_string(),
            reasoning: if reasoning.is_empty() {
                None
            } else {
                Some(reasoning.to_string())
            },
            gen_tps: (gen_tps > 0.0).then_some(gen_tps),
            duration_secs: None,
            tokens,
            image: None,
            images: Vec::new(),
            tool_traces,
            steps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn appends_reasoning_without_duplicates() {
        let mut r = String::new();
        append_reasoning(&mut r, "Thinking about architecture.");
        assert_eq!(r, "Thinking about architecture.");

        // Duplicate delta should not be appended again
        append_reasoning(&mut r, "Thinking about architecture.");
        assert_eq!(r, "Thinking about architecture.");

        // New distinct delta appends with double newline
        append_reasoning(&mut r, "Next consideration.");
        assert_eq!(
            r,
            "Thinking about architecture.\n\nNext consideration."
        );
    }

    #[core::prelude::v1::test]
    fn builds_partial_turn_correctly() {
        let empty = build_partial_turn("", "", Vec::new(), Vec::new(), 0.0, None);
        assert!(empty.is_none());

        let traces = vec![ToolTrace {
            name: "read_file".to_string(),
            arguments: "{}".to_string(),
            output: "test output".to_string(),
        }];
        let partial = build_partial_turn(
            "partial content",
            "reasoning step",
            traces,
            Vec::new(),
            24.5,
            Some(42),
        );
        assert!(partial.is_some());
        let turn = partial.unwrap();
        assert_eq!(turn.role, "assistant");
        assert_eq!(turn.content, "partial content");
        assert_eq!(turn.reasoning.as_deref(), Some("reasoning step"));
        assert_eq!(turn.gen_tps, Some(24.5));
        assert_eq!(turn.tokens, Some(42));
        assert_eq!(turn.tool_traces.len(), 1);
    }

    #[core::prelude::v1::test]
    fn prunes_old_tool_results_preserving_recent_and_errors() {
        let big = "x".repeat(1000);
        let err_big = format!("Error: {}", "e".repeat(1000));
        let mut msgs = vec![
            serde_json::json!({"role": "system", "content": "sys"}),
            serde_json::json!({"role": "tool", "name": "read_file", "content": big}),
            serde_json::json!({"role": "tool", "name": "exec", "content": err_big}),
            serde_json::json!({"role": "tool", "name": "grep_files", "content": big}),
        ];

        // Soft prune: keep last 1 tool message, skip errors
        let reclaimed = prune_old_tool_results(&mut msgs, 1, 200, false);
        assert!(reclaimed > 800);
        assert!(msgs[1]["content"].as_str().unwrap().starts_with("[Pruned read_file"));
        assert!(msgs[2]["content"].as_str().unwrap().starts_with("Error:"));
        assert_eq!(msgs[3]["content"].as_str().unwrap().len(), 1000);

        // Aggressive prune: also prune old errors
        let reclaimed_hard = prune_old_tool_results(&mut msgs, 1, 200, true);
        assert!(reclaimed_hard > 800);
        assert!(msgs[2]["content"].as_str().unwrap().starts_with("[Pruned exec"));
    }

    #[core::prelude::v1::test]
    fn detects_context_overflow_errors() {
        assert!(is_context_overflow_error("request exceeds n_ctx limit"));
        assert!(is_context_overflow_error("maximum context length reached"));
        assert!(!is_context_overflow_error("connection refused"));
    }

    #[core::prelude::v1::test]
    fn clamps_even_newest_oversized_tool_result() {
        let giant = "C:\\Temp\\ymd-ff-final\\cache2\\entry_0123456789abcdef\n".repeat(4000);
        let mut msgs = vec![
            serde_json::json!({"role": "system", "content": "sys"}),
            serde_json::json!({"role": "user", "content": "check profile"}),
            serde_json::json!({"role": "tool", "name": "exec", "content": giant}),
        ];

        let reclaimed = clamp_oversized_tool_results(&mut msgs, 4000, 12_000, 1_000);
        assert!(reclaimed > 150_000);
        let clamped = msgs[2]["content"].as_str().unwrap();
        assert!(clamped.len() <= 12_050);
        assert!(clamped.contains("omitted"));
    }

    #[core::prelude::v1::test]
    fn emergency_clamp_shrinks_latest_tool_below_budget() {
        let big = "line of output 1234567890\n".repeat(1200);
        let mut msgs = vec![
            serde_json::json!({"role": "system", "content": "sys"}),
            serde_json::json!({"role": "tool", "name": "exec", "content": big}),
        ];

        let reclaimed = clamp_oversized_tool_results(&mut msgs, 1000, 6000, 500);
        assert!(reclaimed > 20_000);
        assert!(estimate_messages_tokens(&msgs) <= 1050);
    }
}
