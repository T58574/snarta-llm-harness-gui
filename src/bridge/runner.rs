//! Headless bridge runner: polls Telegram, drives one agent turn at a time
//! through `spawn_agent_turn`, and renders `AgentEvent`s back as messages.
//!
//! Sessions are stored per chat in `life/sessions/telegram_<chat_id>.jsonl`
//! so the GUI and the bridge never share one JSONL file. Config, active model,
//! persona, and workspace cwd are reloaded from disk before each turn so edits
//! made in the GUI take effect without restarting the bridge.

use crate::bridge::format::{
    LIVE_FLUSH_LIMIT, escape_html, format_tool_status, md_to_html, split_message,
};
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
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const ACTIVE_POLL_TIMEOUT_SECS: u64 = 2;
const POLL_ERROR_BACKOFF: Duration = Duration::from_secs(3);
const POLL_ERROR_LOG_INTERVAL: Duration = Duration::from_secs(60);

struct ActiveTurn {
    handle: JoinHandle<()>,
    cancel: Arc<AtomicBool>,
}

/// The single transport-facing surface of the bridge.
///
/// The poll loop keeps at most one worker thread active at a time without
/// blocking on it, so `/cancel` can interrupt a running generation and
/// concurrent messages receive an immediate busy notice.
pub struct BridgeRunner {
    paths: AppPaths,
    cfg: Config,
    logger: Logger,
    client: TelegramClient,
}

fn load_persona_or_default(paths: &AppPaths, name: &str) -> Persona {
    let _ = persona::ensure_default_persona(&paths.personas_dir());
    persona::load_persona(&paths.personas_dir(), name)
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
        })
}

fn resolve_active_model(
    paths: &AppPaths,
    preferred: Option<&str>,
    fallback: Option<&str>,
) -> Option<GgufMeta> {
    let models = gguf::scan_models_dir(&paths.models_dir()).unwrap_or_default();
    if let Some(name) = preferred
        && let Some(m) = models.iter().find(|m| m.file_name == name)
    {
        return Some(m.clone());
    }
    if let Some(name) = fallback
        && let Some(m) = models.iter().find(|m| m.file_name == name)
    {
        return Some(m.clone());
    }
    models.into_iter().next()
}

/// Normalize a slash command like `/start@mybot` to `/start`.
fn normalize_command(text: &str) -> Option<&str> {
    let first = text.split_whitespace().next()?;
    if !first.starts_with('/') {
        return None;
    }
    Some(first.split('@').next().unwrap_or(first))
}

impl BridgeRunner {
    pub fn new(paths: AppPaths, cfg: Config, logger: Logger) -> Self {
        let client = TelegramClient::with_proxy(
            cfg.telegram.bot_token.clone(),
            &cfg.telegram.proxy_url,
        );
        Self {
            paths,
            cfg,
            logger,
            client,
        }
    }

    fn log_info(&self, msg: &str) {
        let _ = self.logger.info(msg);
    }

    fn log_error(&self, msg: &str) {
        let _ = self.logger.error(msg);
    }

    fn latest_config(&self) -> Config {
        Config::load_or_create(&self.paths.config_file())
            .map(|(c, _)| c)
            .unwrap_or_else(|_| self.cfg.clone())
    }

    fn effective_cwd(&self, cfg: &Config) -> PathBuf {
        cfg.default_working_dir
            .as_deref()
            .and_then(|raw| {
                crate::gui::state::resolve_existing_dir(&self.paths.cwd, &self.paths.life_dir(), raw)
            })
            .unwrap_or_else(|| self.paths.cwd.clone())
    }

    fn session_path(&self, chat_id: i64) -> PathBuf {
        self.paths
            .sessions_dir()
            .join(format!("telegram_{chat_id}.jsonl"))
    }

    fn load_session(&self, chat_id: i64, persona_name: &str, model_name: Option<&str>) -> Session {
        let path = self.session_path(chat_id);
        if let Ok(session) = Session::load(&path) {
            return session;
        }
        let mut session = Session {
            id: format!("telegram_{chat_id}"),
            path,
            title: format!("Telegram {chat_id}"),
            persona: persona_name.to_string(),
            model: model_name.map(ToOwned::to_owned),
            updated_ts: 0,
            turns: Vec::new(),
            last_compact: None,
            mem_notices: Vec::new(),
        };
        let _ = session.ensure_persisted();
        session
    }

    fn active_endpoint(&self) -> Option<(String, u16, String, u32, String)> {
        let lock = crate::server::LockState::read_active(&self.paths.lock_file())?;
        Some((lock.host, lock.port, lock.api_key, lock.ctx, lock.model))
    }

    fn is_allowed(&self, chat_id: i64) -> bool {
        self.cfg.telegram.allowed_chat_ids.contains(&chat_id)
    }

    fn reap_finished(&self, active: &mut Option<ActiveTurn>) {
        if active.as_ref().is_some_and(|t| t.handle.is_finished())
            && let Some(finished) = active.take()
            && finished.handle.join().is_err()
        {
            self.log_error("telegram worker thread panicked");
        }
    }

    /// Run the long-poll loop until `stop` is set.
    pub fn run(&self, stop: &AtomicBool) {
        let mut offset: i64 = 0;
        let mut active: Option<ActiveTurn> = None;
        let mut last_poll_err: Option<(String, Instant)> = None;

        if let Some(proxy) = self.client.proxy_label() {
            self.log_info(&format!("telegram bridge starting via proxy {proxy}"));
        } else {
            self.log_info("telegram bridge starting (direct connection)");
        }
        match self.client.get_me() {
            Ok(Some(username)) => {
                self.log_info(&format!("telegram bridge connected as @{username}"));
            }
            Ok(None) => {
                self.log_info("telegram bridge connected");
            }
            Err(e) => {
                self.log_error(&format!("telegram getMe failed: {e}"));
            }
        }
        if self.cfg.telegram.allowed_chat_ids.is_empty() {
            self.log_info(
                "telegram: allowed_chat_ids is empty; all incoming messages will be ignored",
            );
        }

        while !stop.load(Ordering::SeqCst) {
            self.reap_finished(&mut active);
            let poll_timeout = if active.is_some() {
                self.cfg
                    .telegram
                    .poll_timeout_secs
                    .min(ACTIVE_POLL_TIMEOUT_SECS)
            } else {
                self.cfg.telegram.poll_timeout_secs
            };
            let updates = match self.client.get_updates(offset, poll_timeout) {
                Ok(u) => {
                    last_poll_err = None;
                    u
                }
                Err(e) => {
                    let msg = e.to_string();
                    let should_log = match &last_poll_err {
                        Some((prev, at)) => prev != &msg || at.elapsed() >= POLL_ERROR_LOG_INTERVAL,
                        None => true,
                    };
                    if should_log {
                        self.log_error(&format!("telegram getUpdates failed: {msg}"));
                        last_poll_err = Some((msg, Instant::now()));
                    }
                    std::thread::sleep(POLL_ERROR_BACKOFF);
                    continue;
                }
            };

            for update in updates {
                offset = update.update_id + 1;
                let Some(message) = update.message else {
                    continue;
                };
                let chat_id = message.chat.id;
                if !self.is_allowed(chat_id) {
                    self.log_info(&format!(
                        "telegram: ignoring message from unauthorized chat {chat_id}"
                    ));
                    continue;
                }

                self.reap_finished(&mut active);
                let cmd = message.text.as_deref().and_then(normalize_command);
                if cmd.is_some_and(|c| c.eq_ignore_ascii_case("/cancel")) {
                    if let Some(turn) = &active {
                        turn.cancel.store(true, Ordering::SeqCst);
                        let _ = self.client.send_message(chat_id, "⏹ Останавливаю генерацию...");
                    } else {
                        let _ = self
                            .client
                            .send_message(chat_id, "Нет активной генерации для отмены.");
                    }
                    continue;
                }
                if cmd.is_some_and(|c| c.eq_ignore_ascii_case("/start")) {
                    let _ = self.client.send_message(
                        chat_id,
                        "Snarta bridge онлайн. Отправь сообщение — отвечу здесь.\nКоманды: /new, /cancel",
                    );
                    continue;
                }
                if active.is_some() {
                    let _ = self.client.send_message(
                        chat_id,
                        "⏳ Генерация ещё идёт. Отправь /cancel, чтобы остановить.",
                    );
                    continue;
                }

                let cancel = Arc::new(AtomicBool::new(false));
                let worker_cancel = Arc::clone(&cancel);
                let runner = self.clone_for_worker();
                let handle = std::thread::spawn(move || {
                    if let Err(e) = runner.handle_message(chat_id, message, worker_cancel) {
                        runner.log_error(&format!("telegram turn error: {e}"));
                    }
                });
                active = Some(ActiveTurn { handle, cancel });
            }
        }

        if let Some(turn) = active {
            turn.cancel.store(true, Ordering::SeqCst);
            let _ = turn.handle.join();
        }
        self.log_info("telegram bridge stopped");
    }

    fn clone_for_worker(&self) -> Self {
        Self {
            paths: self.paths.clone(),
            cfg: self.cfg.clone(),
            logger: self.logger.clone(),
            client: self.client.clone(),
        }
    }

    fn handle_message(
        &self,
        chat_id: i64,
        message: Message,
        cancel: Arc<AtomicBool>,
    ) -> std::io::Result<()> {
        let text = message.text.clone().unwrap_or_default();
        let trimmed = text.trim();
        let cmd = normalize_command(trimmed);
        if cmd.is_some_and(|c| c.eq_ignore_ascii_case("/new")) {
            let path = self.session_path(chat_id);
            if path.is_file() {
                let _ = std::fs::remove_file(&path);
            }
            let _ = self
                .client
                .send_message(chat_id, "Начата новая Telegram-сессия.");
            return Ok(());
        }

        let mut images: Vec<PathBuf> = Vec::new();
        if let Some(photo) = message.photo.as_ref().filter(|p| !p.is_empty()) {
            let largest = photo.iter().max_by_key(|p| p.width * p.height).unwrap();
            match self.client.download_file(
                &largest.file_id,
                Some(&largest.file_unique_id),
                &self.paths.attachments_dir(),
            ) {
                Ok(path) => images.push(path),
                Err(e) => self.log_error(&format!("telegram photo download failed: {e}")),
            }
        } else if let Some(document) = message.document.as_ref() {
            let is_image = document
                .mime_type
                .as_deref()
                .is_some_and(|m| m.starts_with("image/"));
            if is_image {
                match self.client.download_file(
                    &document.file_id,
                    document.file_unique_id.as_deref(),
                    &self.paths.attachments_dir(),
                ) {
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
        let prompt = if user_text.is_empty() {
            "Describe this image.".to_string()
        } else {
            user_text
        };
        self.run_turn(chat_id, prompt, images, cancel)
    }

    fn run_turn(
        &self,
        chat_id: i64,
        user_text: String,
        images: Vec<PathBuf>,
        cancel: Arc<AtomicBool>,
    ) -> std::io::Result<()> {
        let Some((host, port, api_key, lock_ctx, lock_model)) = self.active_endpoint() else {
            let _ = self.client.send_message(
                chat_id,
                "Сервер llama.cpp не запущен. Запусти модель в Snarta перед отправкой сообщения.",
            );
            return Ok(());
        };

        let cfg = self.latest_config();
        let cwd = self.effective_cwd(&cfg);
        let persona = load_persona_or_default(&self.paths, &cfg.default_persona);
        let active_model = resolve_active_model(
            &self.paths,
            Some(lock_model.as_str()).filter(|s| !s.is_empty()),
            cfg.active_model.as_deref(),
        );
        let model_name = active_model
            .as_ref()
            .map(|m| m.file_name.as_str())
            .or_else(|| (!lock_model.is_empty()).then_some(lock_model.as_str()))
            .or(cfg.active_model.as_deref());

        let mut session = self.load_session(chat_id, &persona.name, model_name);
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

        let mut settings = match model_name {
            Some(name) => cfg.model_settings(name),
            None => cfg.model_defaults.clone(),
        };
        settings.reasoning_effort = gguf::resolve_reasoning_effort(
            &settings.reasoning_effort,
            active_model
                .as_ref()
                .and_then(|m| m.supported_reasoning_efforts.as_deref()),
        );
        let active_ctx = if lock_ctx > 0 {
            lock_ctx
        } else if settings.ctx > 0 {
            settings.ctx
        } else {
            cfg.model_defaults.ctx
        };

        let system_prompt = build_system_prompt(
            &persona,
            &self.paths.memory_file(),
            &cwd,
            cfg.limits.memory_token_limit,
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
            cwd,
            life_dir: self.paths.life_dir(),
            max_read_file_bytes: cfg.limits.max_read_file_bytes,
            max_tool_steps: cfg.limits.max_tool_steps,
            max_ctx_tokens: active_ctx,
            supports_enable_thinking: active_model
                .as_ref()
                .is_none_or(|m| m.supports_enable_thinking),
        };
        let stream = spawn_agent_turn(agent_config, messages);
        let _ = self.client.send_chat_action(chat_id, "typing");
        let session_path = session.path.clone();
        self.drain_events(
            chat_id,
            stream.rx,
            stream.cancel,
            cancel,
            &session_path,
            Duration::from_millis(cfg.telegram.edit_interval_ms),
        )?;
        Ok(())
    }

    fn drain_events(
        &self,
        chat_id: i64,
        rx: Receiver<AgentEvent>,
        stream_cancel: Arc<AtomicBool>,
        external_cancel: Arc<AtomicBool>,
        session_path: &Path,
        edit_interval: Duration,
    ) -> std::io::Result<()> {
        let mut buffer = String::new();
        let mut live_message_id: Option<i64> = None;
        let mut last_flush = Instant::now();
        let mut pending_status: Option<String> = None;
        let mut tool_statuses: HashMap<(usize, usize), String> = HashMap::new();

        loop {
            if external_cancel.load(Ordering::SeqCst) {
                stream_cancel.store(true, Ordering::SeqCst);
            }
            let event = match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(ev) => ev,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            };
            match event {
                AgentEvent::ContentDelta { delta, .. } => {
                    buffer.push_str(&delta);
                    if last_flush.elapsed() >= edit_interval
                        && buffer.chars().count() <= LIVE_FLUSH_LIMIT
                    {
                        self.flush_live(
                            chat_id,
                            &mut live_message_id,
                            &buffer,
                            &mut pending_status,
                            &tool_statuses,
                        );
                        last_flush = Instant::now();
                    }
                }
                AgentEvent::ReasoningDelta { .. } => {}
                AgentEvent::ToolStarted {
                    step_idx,
                    call_idx,
                    name,
                    arguments,
                    ..
                } => {
                    tool_statuses.insert(
                        (step_idx, call_idx),
                        escape_html(&format_tool_status(&name, &arguments)),
                    );
                    if last_flush.elapsed() >= Duration::from_millis(250) {
                        self.flush_live(
                            chat_id,
                            &mut live_message_id,
                            &buffer,
                            &mut pending_status,
                            &tool_statuses,
                        );
                        last_flush = Instant::now();
                    }
                }
                AgentEvent::ToolFinished {
                    step_idx, call_idx, ..
                } => {
                    tool_statuses.remove(&(step_idx, call_idx));
                }
                AgentEvent::MemoryNotice(fact) => {
                    let _ = self
                        .client
                        .send_message(chat_id, &format!("🧠 {}", escape_html(&fact)));
                }
                AgentEvent::CwdChanged(path) => {
                    let _ = self.client.send_message(
                        chat_id,
                        &format!("📂 cwd: {}", escape_html(&path.display().to_string())),
                    );
                }
                AgentEvent::UsageUpdate { .. } => {}
                AgentEvent::StepStarted { .. } => {}
                AgentEvent::TurnComplete { turn, .. } => {
                    let _ = self.persist_turn(session_path, &turn);
                    self.send_final(chat_id, &mut live_message_id, &turn.content);
                    return Ok(());
                }
                AgentEvent::Cancelled { partial_turn } => {
                    if let Some(turn) = partial_turn {
                        let _ = self.persist_turn(session_path, &turn);
                        let content = if turn.content.trim().is_empty() {
                            "(генерация остановлена)"
                        } else {
                            &turn.content
                        };
                        self.send_final(chat_id, &mut live_message_id, content);
                    } else {
                        self.send_final(chat_id, &mut live_message_id, "(генерация остановлена)");
                    }
                    return Ok(());
                }
                AgentEvent::Error(err) => {
                    let msg = format!("⚠️ {}", escape_html(&err));
                    if let Some(id) = live_message_id.take() {
                        if self.client.edit_message(chat_id, id, &msg).is_err() {
                            let _ = self.client.send_message(chat_id, &msg);
                        }
                    } else {
                        let _ = self.client.send_message(chat_id, &msg);
                    }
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
        tool_statuses: &HashMap<(usize, usize), String>,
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
            Some(id) => match self.client.edit_message(chat_id, id, &text) {
                Ok(()) => {
                    *pending_status = Some(text);
                }
                Err(e) if e.is_not_modified() => {
                    *pending_status = Some(text);
                }
                Err(e) if e.is_message_missing() => {
                    if let Ok(new_id) = self.client.send_message(chat_id, &text) {
                        *live_message_id = Some(new_id);
                        *pending_status = Some(text);
                    }
                }
                Err(e) => {
                    if !e.is_rate_limited() {
                        self.log_error(&format!("telegram edit_message failed: {e}"));
                    }
                }
            },
            None => {
                if let Ok(id) = self.client.send_message(chat_id, &text) {
                    *live_message_id = Some(id);
                    *pending_status = Some(text);
                }
            }
        }
    }

    fn send_final(&self, chat_id: i64, live_message_id: &mut Option<i64>, content: &str) {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            let msg = "(пустой ответ)";
            if let Some(id) = live_message_id.take() {
                if self.client.edit_message(chat_id, id, msg).is_err() {
                    let _ = self.client.send_message(chat_id, msg);
                }
            } else {
                let _ = self.client.send_message(chat_id, msg);
            }
            return;
        }
        let chunks = split_message(trimmed, LIVE_FLUSH_LIMIT);
        for (idx, chunk) in chunks.into_iter().enumerate() {
            let html = md_to_html(&chunk);
            if idx == 0
                && let Some(id) = live_message_id.take()
            {
                match self.client.edit_message(chat_id, id, &html) {
                    Ok(()) => continue,
                    Err(e) if e.is_not_modified() => continue,
                    Err(_) => {
                        let escaped = escape_html(&chunk);
                        match self.client.edit_message(chat_id, id, &escaped) {
                            Ok(()) => continue,
                            Err(e) if e.is_not_modified() => continue,
                            Err(_) => {
                                let _ = self.client.send_message(chat_id, &escaped);
                                continue;
                            }
                        }
                    }
                }
            }
            if self.client.send_message(chat_id, &html).is_err() {
                // HTML conversion can still produce markup Telegram rejects
                // (e.g. unbalanced fence from a hard split); fall back to
                // plain escaped text rather than losing the answer.
                let _ = self.client.send_message(chat_id, &escape_html(&chunk));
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
            .finish()
    }
}

/// Background-thread entry point. Blocks until the GUI exits (`stop` is set
/// from `run_app`), polling Telegram in the meantime. A missing model or
/// server is not fatal: the bridge answers with a status notice instead of
/// crashing.
pub fn start_bridge(paths: AppPaths, cfg: Config, logger: Logger, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let runner = BridgeRunner::new(paths, cfg, logger);
        runner.run(&stop);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_bot_commands() {
        assert_eq!(normalize_command("/start"), Some("/start"));
        assert_eq!(normalize_command("/start@snartaaibot"), Some("/start"));
        assert_eq!(normalize_command("/cancel@my_bot extra"), Some("/cancel"));
        assert_eq!(normalize_command("hello world"), None);
        assert_eq!(normalize_command(""), None);
    }
}
