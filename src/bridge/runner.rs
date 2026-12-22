//! Headless bridge runner: polls Telegram, drives one agent turn at a time
//! through `spawn_agent_turn`, and renders `AgentEvent`s back as messages.
//!
//! Sessions are stored per chat in `life/sessions/telegram_<chat_id>.jsonl`
//! so the GUI and the bridge never share one JSONL file. State is rebuilt
//! from disk on every turn (append -> build -> spawn -> append), which keeps
//! the bridge stateless across restarts and matches how the GUI's
//! `Workspace` treats sessions.

use crate::bridge::format::{LIVE_FLUSH_LIMIT, MAX_MESSAGE_LEN, format_tool_status, md_to_html, split_message};
use crate::bridge::telegram::{Message, TelegramClient};
use crate::chat::engine::{AgentConfig, AgentEvent, spawn_agent_turn};
use crate::chat::prompt::{build_context_json_messages, build_system_prompt};
use crate::chat::session::{ChatTurn, Session};
use crate::config::Config;
use crate::gguf::{self, GgufMeta};
use crate::log::Logger;
use crate::paths::AppPaths;
use crate::persona::{self, Persona};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// The single transport-facing surface of the bridge.
///
/// `run_turn` is synchronous on purpose: the caller holds the "one turn at
/// a time" guarantee by spawning one worker thread per accepted update and
/// waiting on `JoinHandle`s before polling again. All rendering decisions
/// live here; `telegram.rs` stays a plain Bot API client.
pub struct BridgeRunner {
    paths: AppPaths,
    cfg: Config,
    logger: Logger,
    client: TelegramClient,
    persona: Persona,
    active_model: Option<GgufMeta>,
}

struct TurnGuard {
    active: bool,
}

impl TurnGuard {
    fn new() -> Self {
        Self { active: false }
    }

    fn is_active(&self) -> bool {
        self.active
    }

    fn set_active(&mut self, value: bool) {
        self.active = value;
    }
}

impl BridgeRunner {
    pub fn new(paths: AppPaths, cfg: Config, logger: Logger) -> Self {
        let _ = persona::ensure_default_persona(&paths.personas_dir());
        let persona = persona::load_persona(&paths.personas_dir(), &cfg.default_persona)
            .or_else(|_| persona::load_persona(&paths.personas_dir(), "default"))
            .unwrap_or_else(|_| Persona {
                name: persona::DEFAULT_PERSONA_NAME.to_string(),
                display_name: persona::DEFAULT_PERSONA_NAME.to_string(),
                path: paths.personas_dir().join("default.md"),
                system_prompt: persona::DEFAULT_PERSONA_PROMPT.to_string(),
                description: None,
                age: None,
                character: None,
                modifiers: None,
                avatar_path: None,
                avatar_bg_path: None,
                avatar_image: None,
                avatar_bg_image: None,
            });
        let active_model = gguf::scan_models_dir(&paths.models_dir())
            .unwrap_or_default()
            .into_iter()
            .find(|m| cfg.active_model.as_deref() == Some(&m.file_name))
            .or_else(|| gguf::scan_models_dir(&paths.models_dir()).unwrap_or_default().into_iter().next());
        let client = TelegramClient::new(cfg.telegram.bot_token.clone());
        Self {
            paths,
            cfg,
            logger,
            client,
            persona,
            active_model,
        }
    }

    fn log_info(&self, msg: &str) {
        let _ = self.logger.info(msg);
    }

    fn log_error(&self, msg: &str) {
        let _ = self.logger.error(msg);
    }

    fn session_path(&self, chat_id: i64) -> PathBuf {
        self.paths
            .sessions_dir()
            .join(format!("telegram_{chat_id}.jsonl"))
    }

    fn load_session(&self, chat_id: i64) -> Session {
        let path = self.session_path(chat_id);
        if let Ok(session) = Session::load(&path) {
            return session;
        }
        let mut session = Session {
            id: format!("telegram_{chat_id}"),
            path,
            title: format!("Telegram {chat_id}"),
            persona: self.persona.name.clone(),
            model: self.active_model.as_ref().map(|m| m.file_name.clone()),
            updated_ts: 0,
            turns: Vec::new(),
            last_compact: None,
            mem_notices: Vec::new(),
        };
        let _ = session.ensure_persisted();
        session
    }

    fn settings_for_active(&self) -> crate::config::ModelSettings {
        match &self.active_model {
            Some(meta) => self.cfg.model_settings(&meta.file_name),
            None => self.cfg.model_defaults.clone(),
        }
    }

    fn active_endpoint(&self) -> Option<(String, u16, String, u32)> {
        let lock = crate::server::LockState::read_active(&self.paths.lock_file())?;
        Some((lock.host, lock.port, lock.api_key, lock.ctx))
    }

    fn is_allowed(&self, chat_id: i64) -> bool {
        self.cfg.telegram.allowed_chat_ids.contains(&chat_id)
    }

    /// Run the long-poll loop until `stop` is set. Messages that arrive while
    /// a turn is running are answered with a short notice and dropped.
    pub fn run(&self, stop: &std::sync::atomic::AtomicBool) {
        let mut offset: i64 = 0;
        let mut guard = TurnGuard::new();
        self.log_info("telegram bridge started");
        while !stop.load(std::sync::atomic::Ordering::SeqCst) {
            for update in self.client.get_updates(offset, self.cfg.telegram.poll_timeout_secs) {
                offset = update.update_id + 1;
                let Some(message) = update.message else {
                    continue;
                };
                if !self.is_allowed(message.chat.id) {
                    self.log_info(&format!(
                        "telegram: ignoring message from unauthorized chat {}",
                        message.chat.id
                    ));
                    continue;
                }
                if guard.is_active() {
                    let _ = self.client.send_message(
                        message.chat.id,
                        "⏳ Generation in progress; wait for completion.",
                    );
                    continue;
                }
                guard.set_active(true);
                let chat_id = message.chat.id;
                let runner = self.clone_for_worker();
                std::thread::spawn(move || {
                    let _ = runner.handle_message(chat_id, message);
                })
                .join()
                .unwrap_or_else(|_| self.log_error("telegram worker thread panicked"));
                guard.set_active(false);
            }
        }
        self.log_info("telegram bridge stopped");
    }

    fn clone_for_worker(&self) -> Self {
        Self {
            paths: self.paths.clone(),
            cfg: self.cfg.clone(),
            logger: self.logger.clone(),
            client: TelegramClient::new(self.cfg.telegram.bot_token.clone()),
            persona: self.persona.clone(),
            active_model: self.active_model.clone(),
        }
    }

    fn handle_message(&self, chat_id: i64, message: Message) -> std::io::Result<()> {
        let text = message.text.clone().unwrap_or_default();
        let trimmed = text.trim();
        if trimmed.eq_ignore_ascii_case("/start") {
            let _ = self.client.send_message(
                chat_id,
                "Snarta bridge is online. Send a message and I will answer here.",
            );
            return Ok(());
        }
        if trimmed.eq_ignore_ascii_case("/cancel") {
            // Cancellation is only possible while a worker thread is running;
            // the single-worker guard means a /cancel arriving now simply
            // means no turn is active. Keep the command for future use.
            let _ = self.client.send_message(chat_id, "No active generation to cancel.");
            return Ok(());
        }
        if trimmed.eq_ignore_ascii_case("/new") {
            let path = self.session_path(chat_id);
            if path.is_file() {
                let _ = std::fs::remove_file(&path);
            }
            let _ = self.client.send_message(chat_id, "New Telegram session started.");
            return Ok(());
        }

        let mut images: Vec<PathBuf> = Vec::new();
        if let Some(photo) = message.photo.as_ref().filter(|p| !p.is_empty()) {
            let largest = photo.iter().max_by_key(|p| p.width * p.height).unwrap();
            match self
                .client
                .download_file(&largest.file_id, &self.paths.attachments_dir())
            {
                Ok(path) => images.push(path),
                Err(e) => self.log_error(&format!("telegram photo download failed: {e}")),
            }
        } else if let Some(document) = message.document.as_ref() {
            let is_image = document
                .mime_type
                .as_deref()
                .is_some_and(|m| m.starts_with("image/"));
            if is_image {
                match self
                    .client
                    .download_file(&document.file_id, &self.paths.attachments_dir())
                {
                    Ok(path) => images.push(path),
                    Err(e) => self.log_error(&format!("telegram document download failed: {e}")),
                }
            }
        }

        let caption = message.caption.clone().unwrap_or_default();
        let user_text = if trimmed.is_empty() && !caption.trim().is_empty() {
            caption.trim().to_string()
        } else {
            trimmed.to_string()
        };
        if user_text.is_empty() && images.is_empty() {
            return Ok(());
        }
        if user_text.is_empty() {
            // Image-only message: keep the turn but describe the image.
            self.run_turn(chat_id, "Describe this image.".to_string(), images)
        } else {
            self.run_turn(chat_id, user_text, images)
        }
    }

    fn run_turn(&self, chat_id: i64, user_text: String, images: Vec<PathBuf>) -> std::io::Result<()> {
        let mut session = self.load_session(chat_id);
        let image_paths: Vec<String> = images
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let user_turn = ChatTurn {
            role: "user".to_string(),
            content: user_text,
            reasoning: None,
            gen_tps: None,
            duration_secs: None,
            tokens: None,
            image: image_paths.first().cloned(),
            images: image_paths,
            tool_traces: Vec::new(),
            steps: Vec::new(),
        };
        session.append_turn_with_tools(user_turn)?;
        let Some((host, port, api_key, lock_ctx)) = self.active_endpoint() else {
            let _ = self.client.send_message(
                chat_id,
                "Сервер llama.cpp не запущен. Запустите модель в Snarta перед отправкой сообщения.",
            );
            return Ok(());
        };

        let mut settings = self.settings_for_active();
        settings.reasoning_effort = gguf::resolve_reasoning_effort(
            &settings.reasoning_effort,
            self.active_model
                .as_ref()
                .and_then(|m| m.supported_reasoning_efforts.as_deref()),
        );
        let active_ctx = if lock_ctx > 0 {
            lock_ctx
        } else if settings.ctx > 0 {
            settings.ctx
        } else {
            self.cfg.model_defaults.ctx
        };

        let system_prompt = build_system_prompt(
            &self.persona,
            &self.paths.memory_file(),
            &self.paths.cwd,
            self.cfg.limits.memory_token_limit,
        );
        let (messages, _used) = build_context_json_messages(
            &session,
            &system_prompt.full_text,
            active_ctx,
            settings.max_tokens,
            settings.reasoning_preserve,
        );

        let agent_config = AgentConfig {
            host,
            port,
            api_key: Some(api_key),
            settings,
            cwd: self.paths.cwd.clone(),
            life_dir: self.paths.life_dir(),
            max_read_file_bytes: self.cfg.limits.max_read_file_bytes,
            max_tool_steps: self.cfg.limits.max_tool_steps,
            max_ctx_tokens: active_ctx,
            supports_enable_thinking: self
                .active_model
                .as_ref()
                .is_none_or(|m| m.supports_enable_thinking),
        };
        let stream = spawn_agent_turn(agent_config, messages);
        let _ = self.client.send_chat_action(chat_id, "typing");
        let session_path = session.path.clone();
        self.drain_events(chat_id, stream.rx, &session_path)?;
        Ok(())
    }

    fn drain_events(
        &self,
        chat_id: i64,
        rx: Receiver<AgentEvent>,
        session_path: &Path,
    ) -> std::io::Result<()> {
        let mut buffer = String::new();
        let mut live_message_id: Option<i64> = None;
        let mut last_flush = Instant::now();
        let mut pending_status: Option<String> = None;
        let mut tool_statuses: HashMap<(usize, usize), String> = HashMap::new();

        while let Ok(event) = rx.recv() {
            match event {
                AgentEvent::ContentDelta { delta, .. } => {
                    buffer.push_str(&delta);
                    if last_flush.elapsed()
                        >= Duration::from_millis(self.cfg.telegram.edit_interval_ms)
                        && buffer.chars().count() <= LIVE_FLUSH_LIMIT
                    {
                        self.flush_live(chat_id, &mut live_message_id, &buffer, &mut pending_status, &mut tool_statuses);
                        last_flush = Instant::now();
                    }
                }
                AgentEvent::ReasoningDelta { .. } => {}
                AgentEvent::ToolStarted { step_idx, call_idx, name, arguments, .. } => {
                    tool_statuses.insert(
                        (step_idx, call_idx),
                        format_tool_status(&name, &arguments),
                    );
                    if last_flush.elapsed() >= Duration::from_millis(250) {
                        self.flush_live(chat_id, &mut live_message_id, &buffer, &mut pending_status, &mut tool_statuses);
                        last_flush = Instant::now();
                    }
                }
                AgentEvent::ToolFinished { step_idx, call_idx, .. } => {
                    tool_statuses.remove(&(step_idx, call_idx));
                }
                AgentEvent::MemoryNotice(fact) => {
                    let _ = self.client.send_message(chat_id, &format!("🧠 {fact}"));
                }
                AgentEvent::CwdChanged(path) => {
                    let _ = self.client.send_message(
                        chat_id,
                        &format!("📂 cwd changed to {}", path.display()),
                    );
                }
                AgentEvent::UsageUpdate { .. } => {}
                AgentEvent::StepStarted { .. } => {}
                AgentEvent::TurnComplete { turn, .. } => {
                    let _ = self.persist_turn(session_path, &turn);
                    self.send_final(chat_id, &turn.content);
                    return Ok(());
                }
                AgentEvent::Cancelled { partial_turn } => {
                    if let Some(turn) = partial_turn {
                        let _ = self.persist_turn(session_path, &turn);
                        self.send_final(chat_id, &turn.content);
                    }
                    return Ok(());
                }
                AgentEvent::Error(err) => {
                    let _ = self.client.send_message(chat_id, &format!("⚠️ {err}"));
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn flush_live(
        &self,
        chat_id: i64,
        live_message_id: &mut Option<i64>,
        buffer: &str,
        pending_status: &mut Option<String>,
        tool_statuses: &mut HashMap<(usize, usize), String>,
    ) {
        if buffer.trim().is_empty() && tool_statuses.is_empty() {
            return;
        }
        let mut text = String::new();
        if !buffer.trim().is_empty() {
            text.push_str(&md_to_html(buffer.trim()));
        }
        if !tool_statuses.is_empty() {
            if !text.is_empty() {
                text.push('\n');
            }
            let mut statuses: Vec<&String> = tool_statuses.values().collect();
            statuses.sort();
            for status in statuses {
                text.push_str(status);
                text.push('\n');
            }
        }
        let Some(text) = (!text.trim().is_empty()).then_some(text.trim().to_string()) else {
            return;
        };
        if pending_status.as_deref() == Some(text.as_str()) {
            return;
        }
        match *live_message_id {
            Some(id) => {
                if self.client.edit_message(chat_id, id, &text).is_err() {
                    if let Ok(new_id) = self.client.send_message(chat_id, &text) {
                        *live_message_id = Some(new_id);
                    }
                } else {
                    *pending_status = Some(text);
                }
            }
            None => {
                if let Ok(id) = self.client.send_message(chat_id, &text) {
                    *live_message_id = Some(id);
                    *pending_status = Some(text);
                }
            }
        }
    }

    fn send_final(&self, chat_id: i64, content: &str) {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            let _ = self.client.send_message(chat_id, "(пустой ответ)");
            return;
        }
        for chunk in split_message(trimmed, MAX_MESSAGE_LEN) {
            let html = md_to_html(&chunk);
            if self.client.send_message(chat_id, &html).is_err() {
                // HTML conversion can still produce markup Telegram rejects
                // (e.g. unbalanced fence from a hard split); fall back to
                // plain escaped text rather than losing the answer.
                let _ = self.client.send_message(chat_id, &crate::bridge::format::escape_html(&chunk));
            }
        }
    }

    fn persist_turn(&self, session_path: &Path, turn: &ChatTurn) -> std::io::Result<()> {
        let mut session = Session::load(session_path)?;
        session.append_turn_with_tools(turn.clone())
    }
}

impl std::fmt::Debug for BridgeRunner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BridgeRunner")
            .field("chat_allowed", &self.cfg.telegram.allowed_chat_ids.len())
            .field("has_model", &self.active_model.is_some())
            .finish()
    }
}

/// Background-thread entry point. Blocks until the GUI exits (`stop` is set
/// from `run_app`), polling Telegram in the meantime. A missing model or
/// server is not fatal: the bridge answers with a status notice instead of
/// crashing.
pub fn start_bridge(
    paths: AppPaths,
    cfg: Config,
    logger: Logger,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    std::thread::spawn(move || {
        let runner = BridgeRunner::new(paths, cfg, logger);
        runner.run(&stop);
    });
}
