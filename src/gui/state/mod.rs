mod agent;

#[derive(Debug, Clone)]
pub struct CompactRequest {
    pub path: PathBuf,
    pub covered_messages: usize,
    pub previous_summary: Option<String>,
    pub transcript: String,
    pub manual: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct TelemetrySnapshot {
    pub vram_total_mib: u64,
    pub vram_used_mib: u64,
    pub vram_spill_mib: u64,
    pub ram_total_mib: u64,
    pub ram_used_mib: u64,
}

pub fn measure_vram_snapshot(
    srv_pid: Option<u32>,
    spill_threshold_mib: u64,
    reserve_mib: u64,
) -> TelemetrySnapshot {
    let gpus = gpu::detect_gpus().unwrap_or_default();
    let total = gpus
        .first()
        .map(|g| g.dedicated_vram_mib())
        .or_else(|| gpu::cached_primary_gpu().map(|g| g.dedicated_vram_mib()))
        .unwrap_or(16_384);

    let free = server::measure_free_vram_mib();
    let used = total.saturating_sub(free);
    let spill = if let Some(pid) = srv_pid {
        crate::sysmon::procs::check_server_vram_spill(pid, spill_threshold_mib, free, reserve_mib)
            .shared_mib
    } else {
        0
    };

    let (ram_total_mib, ram_used_mib) = if let Ok(mut sys) = sysinfo::System::new() {
        sys.refresh_memory();
        (
            sys.total_memory() / (1024 * 1024),
            sys.used_memory() / (1024 * 1024),
        )
    } else {
        (0, 0)
    };

    TelemetrySnapshot {
        vram_total_mib: total,
        vram_used_mib: used,
        vram_spill_mib: spill,
        ram_total_mib,
        ram_used_mib,
    }
}

#[cfg(test)]
mod tests;

use crate::chat::engine::ActiveAgentStream;
use crate::chat::session::{ToolTrace, TurnStep};
use crate::chat::workspace::Workspace;
use crate::config::{Config, ModelSettings};
use crate::gpu;
use crate::i18n::{Lang, Strs};
use crate::log::Logger;
use crate::paths::AppPaths;
use crate::server;
use crate::updater::{self, AppUpdateInfo};
use gpui::*;
use std::collections::HashSet;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

pub enum UpdateEvent {
    CheckDone(Result<Option<AppUpdateInfo>, String>),
    InstallDone(Result<PathBuf, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveModal {
    Prepare,
    Models,
    Personas,
}

pub use crate::server::{ServerController, ServerStatus};

#[derive(Debug, Clone)]
pub struct VramTelemetry {
    pub used_mib: u64,
    pub total_mib: u64,
    pub spill_mib: u64,
    pub ram_used_mib: u64,
    pub ram_total_mib: u64,
    pub tps: f64,
    pub active_ctx: u32,
}

pub struct AppState {
    pub paths: AppPaths,
    pub cfg: Config,
    pub workspace: Workspace,
    pub vram: VramTelemetry,
    pub active_stream: Option<ActiveAgentStream>,
    pub streaming_content: String,
    pub streaming_reasoning: String,
    pub streaming_tools: Vec<ToolTrace>,
    pub streaming_steps: Vec<TurnStep>,
    pub collapsed_reasoning: HashSet<String>,
    pub expanded_tools: HashSet<String>,
    pub expanded_turn_menus: HashSet<usize>,
    pub editing_turn: Option<usize>,
    pub pending_input_restore: Option<String>,
    pub pending_title_request: Option<(PathBuf, String, String)>,
    pub pending_compact_request: Option<CompactRequest>,
    pub is_compacting: bool,
    pub is_generating: bool,
    pub attached_images: Vec<PathBuf>,
    pub sidebar_open: bool,
    pub settings_open: bool,
    pub system_menu_open: bool,
    pub active_modal: Option<ActiveModal>,
    pub prepare_candidates: Vec<(crate::sysmon::optimize::PrepareCandidate, bool)>,
    pub prepare_ram_used_mib: u64,
    pub prepare_ram_total_mib: u64,
    pub prepare_last_result: Option<String>,
    pub status_notice: Option<String>,
    pub server: ServerController,
    pub server_status: ServerStatus,
    pub needs_scroll_to_bottom: bool,
    pub stick_to_bottom: bool,
    pub draft_tokens: Option<usize>,
    pub last_gen_tokens: Option<u32>,
    pub last_config_mtime: Option<std::time::SystemTime>,
    pub pending_delete_session: Option<PathBuf>,
    pub available_update: Option<AppUpdateInfo>,
    pub update_checking: bool,
    pub update_installing: bool,
    pub update_status: Option<String>,
    pub update_event_rx: Option<mpsc::Receiver<UpdateEvent>>,
}

impl Deref for AppState {
    type Target = Workspace;

    fn deref(&self) -> &Self::Target {
        &self.workspace
    }
}

impl DerefMut for AppState {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.workspace
    }
}

impl AppState {
    pub fn new(mut paths: AppPaths, mut cfg: Config, logger: Logger) -> Self {
        paths.cwd = crate::tools::security::strip_verbatim_prefix(paths.cwd);
        if let Some(ref raw_dir) = cfg.default_working_dir
            && let Some(resolved) =
                resolve_existing_dir(&paths.cwd, &paths.life_dir(), raw_dir)
        {
            paths.cwd = resolved;
        }
        let workspace = Workspace::new(&paths, &mut cfg);
        let server = ServerController::new(paths.clone(), cfg.clone(), logger.clone());
        let server_status = server.status().clone();

        let initial_ctx = workspace
            .active_model_meta
            .as_ref()
            .map(|m| cfg.model_settings(&m.file_name).ctx)
            .unwrap_or(cfg.model_defaults.ctx);

        let last_config_mtime = std::fs::metadata(paths.config_file())
            .and_then(|m| m.modified())
            .ok();

        let mut state = Self {
            paths,
            cfg,
            workspace,
            vram: VramTelemetry {
                used_mib: 0,
                total_mib: 0,
                spill_mib: 0,
                ram_used_mib: 0,
                ram_total_mib: 0,
                tps: 0.0,
                active_ctx: initial_ctx,
            },
            active_stream: None,
            streaming_content: String::new(),
            streaming_reasoning: String::new(),
            streaming_tools: Vec::new(),
            streaming_steps: Vec::new(),
            collapsed_reasoning: HashSet::new(),
            expanded_tools: HashSet::new(),
            expanded_turn_menus: HashSet::new(),
            editing_turn: None,
            pending_input_restore: None,
            pending_title_request: None,
            pending_compact_request: None,
            is_compacting: false,
            is_generating: false,
            attached_images: Vec::new(),
            sidebar_open: true,
            settings_open: false,
            system_menu_open: false,
            active_modal: None,
            prepare_candidates: Vec::new(),
            prepare_ram_used_mib: 0,
            prepare_ram_total_mib: 0,
            prepare_last_result: None,
            status_notice: None,
            server,
            server_status,
            needs_scroll_to_bottom: true,
            stick_to_bottom: true,
            draft_tokens: Some(0),
            last_gen_tokens: None,
            last_config_mtime,
            pending_delete_session: None,
            available_update: None,
            update_checking: false,
            update_installing: false,
            update_status: None,
            update_event_rx: None,
        };
        state.refresh_vram();
        state.recalculate_used_ctx();
        state
    }

    pub fn lang(&self) -> Lang {
        Lang::from_code(&self.cfg.ui.language)
    }

    pub fn strs(&self) -> Strs {
        Strs::new(self.lang())
    }

    pub fn start_update_check(&mut self) {
        if self.update_checking || self.update_installing {
            return;
        }
        self.update_checking = true;
        self.update_status = Some(self.strs().updates_checking().to_string());
        let (tx, rx) = mpsc::channel();
        self.update_event_rx = Some(rx);
        std::thread::spawn(move || {
            let res = updater::check_latest_update().map_err(|e| e.to_string());
            let _ = tx.send(UpdateEvent::CheckDone(res));
        });
    }

    pub fn start_update_install(&mut self) {
        let Some(info) = self.available_update.clone() else {
            return;
        };
        if self.update_installing {
            return;
        }
        self.update_installing = true;
        self.update_status = Some(self.strs().updates_downloading().to_string());
        let (tx, rx) = mpsc::channel();
        self.update_event_rx = Some(rx);
        std::thread::spawn(move || {
            let res = updater::download_and_verify_installer(&info).map_err(|e| e.to_string());
            let _ = tx.send(UpdateEvent::InstallDone(res));
        });
    }

    pub fn poll_update_events(&mut self) -> bool {
        let Some(rx) = self.update_event_rx.take() else {
            return false;
        };
        match rx.try_recv() {
            Ok(UpdateEvent::CheckDone(Ok(Some(info)))) => {
                let ver = info.version.clone();
                self.available_update = Some(info);
                self.update_checking = false;
                self.update_status = Some(format!("v{ver}"));
                true
            }
            Ok(UpdateEvent::CheckDone(Ok(None))) => {
                self.available_update = None;
                self.update_checking = false;
                self.update_status = Some(self.strs().updates_up_to_date().to_string());
                true
            }
            Ok(UpdateEvent::CheckDone(Err(e))) => {
                self.update_checking = false;
                self.update_status = Some(format!("{}: {e}", self.strs().srv_error()));
                true
            }
            Ok(UpdateEvent::InstallDone(Ok(path))) => {
                self.update_installing = false;
                match updater::launch_installer(&path) {
                    Ok(()) => {
                        let _ = self.save_config();
                        self.server.stop();
                        std::process::exit(0);
                    }
                    Err(e) => {
                        self.update_status = Some(format!("{}: {e}", self.strs().srv_error()));
                    }
                }
                true
            }
            Ok(UpdateEvent::InstallDone(Err(e))) => {
                self.update_installing = false;
                self.update_status = Some(format!("{}: {e}", self.strs().srv_error()));
                true
            }
            Err(mpsc::TryRecvError::Empty) => {
                self.update_event_rx = Some(rx);
                false
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.update_checking = false;
                self.update_installing = false;
                true
            }
        }
    }

    pub(crate) fn active_server_ctx(&self) -> Option<u32> {
        match self.server_status {
            ServerStatus::Running { ctx, .. } if ctx > 0 => Some(ctx),
            _ => None,
        }
    }

    /// Returns the effective `ModelSettings` for a given model file, honoring
    /// user-configured defaults when no per-model override exists.
    pub fn settings_for(&self, model_file: &str) -> ModelSettings {
        self.workspace.settings_for(&self.cfg, model_file)
    }

    /// Returns the effective `ModelSettings` for the active model (or defaults
    /// if no model is selected).
    pub fn settings_for_active(&self) -> ModelSettings {
        self.workspace.settings_for_active(&self.cfg)
    }

    /// Returns the endpoint the chat client should talk to. When a server is
    /// running (ours or adopted via lock file), use its reported host/port;
    /// otherwise fall back to the configured values.
    pub(crate) fn current_endpoint(&self) -> (String, u16) {
        self.server.endpoint()
    }

    pub(crate) fn current_api_key(&self) -> Option<String> {
        self.server.api_key()
    }

    pub fn refresh_vram(&mut self) {
        let srv_pid = match self.server_status {
            ServerStatus::Running { pid, .. } => Some(pid),
            _ => None,
        };
        let snap = measure_vram_snapshot(
            srv_pid,
            self.cfg.vram.shared_spill_threshold_mib,
            self.cfg.vram.reserve_mib,
        );
        self.vram.total_mib = snap.vram_total_mib;
        self.vram.used_mib = snap.vram_used_mib;
        self.vram.spill_mib = snap.vram_spill_mib;
        self.vram.ram_total_mib = snap.ram_total_mib;
        self.vram.ram_used_mib = snap.ram_used_mib;
    }

    pub fn recalculate_used_ctx(&mut self) {
        let active_ctx = self.active_server_ctx();
        self.workspace
            .recalculate_used_ctx(&self.paths, &self.cfg, active_ctx);
        if let Some(ctx) = active_ctx {
            self.vram.active_ctx = ctx;
        } else {
            let settings = self.settings_for_active();
            if settings.ctx > 0 {
                self.vram.active_ctx = settings.ctx;
            }
        }
    }

    pub fn create_new_session(&mut self) {
        // Cancel any in-flight generation before switching sessions so that
        // streaming state does not leak into the new session.
        if self.is_generating {
            self.cancel_generation();
        }
        // Reset cwd to the configured default project directory on a fresh session
        // so an agent's previous `change_dir` doesn't leak into new chats.
        if let Some(ref raw_dir) = self.cfg.default_working_dir
            && let Some(resolved) =
                resolve_existing_dir(&self.paths.cwd, &self.paths.life_dir(), raw_dir)
        {
            self.paths.cwd = resolved;
        }
        let active_ctx = self.active_server_ctx();
        if self
            .workspace
            .create_new_session(&self.paths, &self.cfg, active_ctx)
            .is_ok()
        {
            self.collapsed_reasoning.clear();
            self.expanded_tools.clear();
            self.expanded_turn_menus.clear();
            self.editing_turn = None;
            self.needs_scroll_to_bottom = true;
            self.stick_to_bottom = true;
        }
    }

    pub fn switch_session(&mut self, path: &Path) {
        if self.is_generating {
            self.cancel_generation();
        }
        let active_ctx = self.active_server_ctx();
        if self
            .workspace
            .switch_session(&self.paths, &self.cfg, path, active_ctx)
            .is_ok()
        {
            self.collapsed_reasoning.clear();
            self.expanded_tools.clear();
            self.expanded_turn_menus.clear();
            self.editing_turn = None;
            self.needs_scroll_to_bottom = true;
            self.stick_to_bottom = true;
        }
    }

    pub fn delete_session(&mut self, path: &Path) {
        if self.workspace.session.path == path && self.is_generating {
            self.cancel_generation();
        }
        let active_ctx = self.active_server_ctx();
        match self
            .workspace
            .delete_session(&self.paths, &self.cfg, path, active_ctx)
        {
            Ok(was_active) => {
                if was_active {
                    self.editing_turn = None;
                    self.needs_scroll_to_bottom = true;
                }
            }
            Err(e) => {
                self.status_notice = Some(format!("Failed to delete session: {e}"));
            }
        }
    }

    pub fn apply_generated_title(&mut self, path: &Path, title: &str) {
        if self.workspace.session.path == path {
            let _ = self.workspace.session.set_title(title);
        } else {
            let _ = crate::chat::session::Session::update_title_on_disk(path, title);
        }
        self.workspace.reload_sessions(&self.paths);
    }

    pub fn request_compaction(&mut self, manual: bool) {
        if self.is_compacting {
            if manual {
                self.status_notice = Some("Сжатие контекста уже выполняется…".to_string());
            }
            return;
        }
        let is_running = matches!(self.server_status, ServerStatus::Running { .. });
        if !is_running {
            if manual {
                self.status_notice =
                    Some("Сервер llama.cpp не запущен — сжать контекст нельзя.".to_string());
            }
            return;
        }
        let Some((covered_messages, previous_summary, transcript)) =
            self.workspace.session.build_compaction_payload(4, 24_000)
        else {
            if manual {
                self.status_notice = Some(
                    "Нечего сжимать: в диалоге слишком мало сообщений (последние 4 остаются целиком)."
                        .to_string(),
                );
            }
            return;
        };
        self.is_compacting = true;
        if manual {
            self.status_notice = Some("Сжимаю историю диалога…".to_string());
        }
        self.pending_compact_request = Some(CompactRequest {
            path: self.workspace.session.path.clone(),
            covered_messages,
            previous_summary,
            transcript,
            manual,
        });
    }

    pub fn apply_compaction_result(
        &mut self,
        path: &Path,
        covered_messages: usize,
        manual: bool,
        result: Result<String, String>,
    ) {
        self.is_compacting = false;
        match result {
            Ok(summary) => {
                if self.workspace.session.path == path {
                    let _ = self
                        .workspace
                        .session
                        .append_compact(covered_messages, summary);
                    self.workspace.recalculate_used_ctx(
                        &self.paths,
                        &self.cfg,
                        (self.vram.active_ctx > 0).then_some(self.vram.active_ctx),
                    );
                    self.status_notice = Some(format!(
                        "Контекст сжат: архивировано {covered_messages} сообщ."
                    ));
                } else {
                    let _ = crate::chat::session::Session::append_compact_on_disk(
                        path,
                        covered_messages,
                        summary,
                    );
                    if manual {
                        self.status_notice = Some(format!(
                            "Контекст фоновой сессии сжат ({covered_messages} сообщ.)."
                        ));
                    }
                }
                self.workspace.reload_sessions(&self.paths);
            }
            Err(err) => {
                if manual {
                    self.status_notice = Some(format!("Ошибка сжатия контекста: {err}"));
                }
                let _ = crate::log::Logger::new(
                    self.paths.snarta_log_file(),
                    self.cfg.limits.log_max_bytes,
                )
                .error(&format!("compaction failed: {err}"));
            }
        }
    }

    pub fn start_editing_turn(&mut self, idx: usize) {
        if self.is_generating || idx >= self.workspace.session.turns.len() {
            return;
        }
        self.editing_turn = Some(idx);
    }

    pub fn cancel_editing_turn(&mut self) {
        self.editing_turn = None;
    }

    /// Rolls back the conversation at `idx`:
    /// - For a user turn: truncates `idx..` and restores its text/images into the input dock
    ///   so the user can revise or discard it.
    /// - For an assistant turn: keeps `0..=idx` and truncates all subsequent turns.
    pub fn rollback_to_turn(&mut self, idx: usize) {
        if self.is_generating || idx >= self.workspace.session.turns.len() {
            return;
        }
        let turn = self.workspace.session.turns[idx].clone();
        self.editing_turn = None;
        self.expanded_turn_menus.clear();
        self.collapsed_reasoning.clear();

        if turn.role == "user" {
            let imgs = turn.effective_images();
            let _ = self.workspace.session.truncate_to(idx);
            self.pending_input_restore = Some(turn.content);
            if !imgs.is_empty() {
                self.attached_images = imgs.into_iter().map(PathBuf::from).collect();
            }
        } else {
            let _ = self.workspace.session.truncate_to(idx + 1);
        }

        self.workspace.reload_sessions(&self.paths);
        self.recalculate_used_ctx();
        self.needs_scroll_to_bottom = true;
        self.stick_to_bottom = true;
    }

    /// Commits an inline edit to turn `idx`:
    /// - For a user turn: truncates from `idx` onward, preserves its attached images,
    ///   and sends the edited message to regenerate the response.
    /// - For an assistant turn: updates its content in-place and rewrites the session file.
    pub fn commit_edited_turn(&mut self, idx: usize, new_content: String) {
        if self.is_generating || idx >= self.workspace.session.turns.len() {
            self.editing_turn = None;
            return;
        }
        let trimmed = new_content.trim().to_string();
        let role = self.workspace.session.turns[idx].role.clone();
        let imgs = self.workspace.session.turns[idx].effective_images();

        if trimmed.is_empty() && imgs.is_empty() {
            self.editing_turn = None;
            return;
        }

        self.editing_turn = None;
        self.expanded_turn_menus.clear();

        if role == "user" {
            self.collapsed_reasoning.clear();
            let _ = self.workspace.session.truncate_to(idx);
            self.attached_images = imgs.into_iter().map(PathBuf::from).collect();
            self.workspace.reload_sessions(&self.paths);
            self.send_message(trimmed);
        } else {
            let _ = self.workspace.session.edit_turn_content(idx, trimmed);
            self.workspace.reload_sessions(&self.paths);
            self.recalculate_used_ctx();
        }
    }

    /// Truncates from assistant turn `idx` onward and regenerates the response
    /// from the preceding conversation history.
    pub fn regenerate_from_assistant_turn(&mut self, idx: usize) {
        if self.is_generating || idx >= self.workspace.session.turns.len() {
            return;
        }
        if self.workspace.session.turns[idx].role != "assistant" {
            return;
        }
        self.editing_turn = None;
        self.expanded_turn_menus.clear();
        self.collapsed_reasoning.clear();
        let _ = self.workspace.session.truncate_to(idx);
        self.workspace.reload_sessions(&self.paths);
        self.recalculate_used_ctx();
        self.start_agent_generation();
    }

    pub fn switch_persona(&mut self, persona_name: &str) {
        let active_ctx = self.active_server_ctx();
        self.workspace
            .switch_persona(&self.paths, &mut self.cfg, persona_name, active_ctx);
    }

    pub fn save_persona(
        &mut self,
        input: &crate::persona::PersonaSaveInput,
        set_active: bool,
    ) -> Result<crate::persona::Persona, String> {
        match self.workspace.save_persona(&self.paths, input, set_active) {
            Ok(p) => {
                if set_active {
                    let name = p.name.clone();
                    let active_ctx = self.active_server_ctx();
                    self.workspace
                        .switch_persona(&self.paths, &mut self.cfg, &name, active_ctx);
                }
                Ok(p)
            }
            Err(e) => {
                let msg = format!("Не удалось сохранить персону: {e}");
                self.status_notice = Some(msg.clone());
                Err(msg)
            }
        }
    }

    pub fn toggle_turn_menu(&mut self, idx: usize) {
        if !self.expanded_turn_menus.remove(&idx) {
            self.expanded_turn_menus.insert(idx);
        }
    }

    pub fn is_tool_expanded(&self, key: &str) -> bool {
        self.expanded_tools.contains(key)
    }

    pub fn toggle_tool_expanded(&mut self, key: &str) {
        if !self.expanded_tools.remove(key) {
            self.expanded_tools.insert(key.to_string());
        }
    }

    pub fn switch_model(&mut self, model_file: &str) {
        let active_ctx = self.active_server_ctx();
        self.workspace
            .switch_model(&self.paths, &mut self.cfg, model_file, active_ctx);
    }

    pub fn rescan_models(&mut self) {
        let active_ctx = self.active_server_ctx();
        self.workspace
            .rescan_models(&self.paths, &mut self.cfg, active_ctx);
    }

    pub fn rescan_prepare(&mut self) {
        let srv_pid = match self.server_status {
            ServerStatus::Running { pid, .. } => Some(pid),
            _ => None,
        };
        let plan = crate::sysmon::optimize::scan_prepare_candidates(
            &self.cfg.prepare,
            srv_pid,
        );
        self.prepare_ram_used_mib = plan.ram_used_mib;
        self.prepare_ram_total_mib = plan.ram_total_mib;
        self.prepare_candidates = plan
            .candidates
            .into_iter()
            .map(|h| {
                let rec = h.recommended;
                (h, rec)
            })
            .collect();
    }

    pub fn ignore_prepare_process(&mut self, name: &str) {
        let clean = name.trim();
        if clean.is_empty() {
            return;
        }
        if !self
            .cfg
            .prepare
            .never_list
            .iter()
            .any(|n| n.trim().eq_ignore_ascii_case(clean))
        {
            self.cfg.prepare.never_list.push(clean.to_string());
            let _ = self.save_config();
        }
        self.prepare_last_result = Some(format!(
            "Процесс {clean} добавлен в never_list (больше не предлагается)."
        ));
        self.rescan_prepare();
    }

    pub fn run_prepare_cleanup(&mut self) {
        let target_pids: Vec<u32> = self
            .prepare_candidates
            .iter()
            .filter(|(_, sel)| *sel)
            .flat_map(|(c, _)| c.pids.clone())
            .collect();
        if target_pids.is_empty() {
            return;
        }
        let vram_before = self.vram.used_mib;
        let ram_before = self.prepare_ram_used_mib;

        let report = crate::sysmon::optimize::close_processes_fast(&target_pids);
        self.refresh_vram();
        self.rescan_prepare();

        let vram_freed = vram_before.saturating_sub(self.vram.used_mib);
        let ram_freed = ram_before.saturating_sub(self.prepare_ram_used_mib);
        let mut summary = format!(
            "Закрыто {} проц. · освобождено ~{vram_freed} MB VRAM · ~{ram_freed} MB RAM",
            report.closed_pids
        );
        if report.remaining_pids > 0 {
            summary.push_str(&format!(
                " ({} не удалось закрыть — нет прав или перезапустились)",
                report.remaining_pids
            ));
        }
        self.prepare_last_result = Some(summary);
    }

    pub fn open_modal(&mut self, modal: ActiveModal) {
        if modal == ActiveModal::Models {
            self.rescan_models();
        } else if modal == ActiveModal::Prepare {
            self.prepare_last_result = None;
            self.refresh_vram();
            self.rescan_prepare();
        } else if modal == ActiveModal::Personas {
            self.workspace.reload_personas(&self.paths);
        }
        self.active_modal = Some(modal);
    }

    pub fn toggle_reasoning_collapsed(&mut self, key: &str) {
        if !self.collapsed_reasoning.remove(key) {
            self.collapsed_reasoning.insert(key.to_string());
        }
    }

    pub fn is_reasoning_collapsed(&self, key: &str) -> bool {
        self.collapsed_reasoning.contains(key)
    }

    pub fn start_server_for_model(&mut self, model_name: &str, ctx: u32) {
        // Cancel any in-flight generation before the server goes away.
        self.cancel_generation();

        let meta = match self
            .available_models
            .iter()
            .find(|m| m.file_name == model_name)
            .cloned()
        {
            Some(m) => m,
            None => {
                self.server
                    .set_error(format!("Model '{model_name}' not found"));
                self.server_status = self.server.status().clone();
                return;
            }
        };

        let settings = self.settings_for(model_name);
        self.server.start(meta, settings, ctx);
        self.server_status = self.server.status().clone();
    }

    pub fn stop_server(&mut self) {
        if self.is_generating {
            self.cancel_generation();
        }
        self.server.stop();
        self.server_status = self.server.status().clone();
    }

    pub fn refresh_server_status(&mut self) {
        if self.server_status != *self.server.status() {
            self.server.set_status(self.server_status.clone());
        }
        self.server.update_status();
        self.server_status = self.server.status().clone();
    }

    pub fn save_config(&mut self) -> std::io::Result<()> {
        let cfg_path = self.paths.config_file();
        self.cfg.save(&cfg_path)?;
        self.last_config_mtime = std::fs::metadata(&cfg_path)
            .and_then(|m| m.modified())
            .ok();
        self.server.update_config(self.cfg.clone());
        crate::tools::sync_config_keys(&self.cfg.search, &self.cfg.firecrawl);
        Ok(())
    }

    /// Resolves a user-entered working directory string (supporting `~` and Windows `%ENV%`
    /// prefixes) and returns it only if it exists and is a directory.
    pub fn resolve_configured_working_dir(&self, raw: &str) -> Option<PathBuf> {
        resolve_existing_dir(&self.paths.cwd, &self.paths.life_dir(), raw)
    }

    /// Switches the active agent working directory (`paths.cwd`) and optionally persists it
    /// as `cfg.default_working_dir` in `snarta.toml`.
    pub fn set_working_dir(
        &mut self,
        dir: PathBuf,
        persist_default: bool,
    ) -> std::io::Result<()> {
        let clean = crate::tools::security::strip_verbatim_prefix(dir);
        if !clean.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("Директория не найдена: {}", clean.display()),
            ));
        }
        self.paths.cwd = clean.clone();
        if persist_default {
            self.cfg.default_working_dir = Some(clean.to_string_lossy().into_owned());
            self.save_config()?;
        }
        self.recalculate_used_ctx();
        let short_name = clean
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| clean.display().to_string());
        self.status_notice = Some(format!("Рабочая папка: {short_name}"));
        Ok(())
    }

    /// Applies an updated config, syncs server/tool state, and restarts `llama-server`
    /// if it is running and launch parameters or server endpoint changed.
    /// Returns `true` if a server restart was triggered.
    pub fn apply_updated_config(&mut self, new_cfg: Config) -> bool {
        let old_cfg = std::mem::replace(&mut self.cfg, new_cfg);
        if old_cfg.default_working_dir != self.cfg.default_working_dir
            && let Some(ref raw_dir) = self.cfg.default_working_dir
            && let Some(resolved) =
                resolve_existing_dir(&self.paths.cwd, &self.paths.life_dir(), raw_dir)
        {
            self.paths.cwd = resolved;
        }
        self.server.update_config(self.cfg.clone());
        crate::tools::sync_config_keys(&self.cfg.search, &self.cfg.firecrawl);
        self.recalculate_used_ctx();

        let running_model = match &self.server_status {
            ServerStatus::Running { model, .. } | ServerStatus::Starting { model, .. } => {
                Some(model.clone())
            }
            _ => None,
        };

        if let Some(model) = running_model {
            let old_settings = old_cfg.model_settings(&model);
            let new_settings = self.cfg.model_settings(&model);
            let endpoint_changed = old_cfg.server.host != self.cfg.server.host
                || old_cfg.server.port != self.cfg.server.port;
            if endpoint_changed || crate::server::args::launch_params_changed(&old_settings, &new_settings) {
                self.start_server_for_model(&model, new_settings.ctx);
                return true;
            }
        }
        false
    }

    /// Reloads `snarta.toml` from disk if its modification timestamp changed.
    /// Returns `true` if the configuration changed and was applied.
    pub fn reload_config_if_changed(&mut self) -> bool {
        let cfg_path = self.paths.config_file();
        let Ok(meta) = std::fs::metadata(&cfg_path) else {
            return false;
        };
        let Ok(mtime) = meta.modified() else {
            return false;
        };
        if self.last_config_mtime == Some(mtime) {
            return false;
        }
        self.last_config_mtime = Some(mtime);
        let Ok((new_cfg, _)) = Config::load_or_create(&cfg_path) else {
            return false;
        };
        if new_cfg == self.cfg {
            return false;
        }
        self.apply_updated_config(new_cfg);
        true
    }
}

pub(crate) fn resolve_existing_dir(cwd: &Path, life_dir: &Path, raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let resolved = crate::tools::security::resolve_user_path(cwd, life_dir, trimmed).ok()?;
    let clean = crate::tools::security::strip_verbatim_prefix(resolved);
    clean.is_dir().then_some(clean)
}
