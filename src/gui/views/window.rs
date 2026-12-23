use super::chat::ChatView;
use super::input::InputDock;
use super::modals::{ModelsModal, PersonasModal, PrepareModal, RuntimeModal, SettingsModal};
use super::sidebar::Sidebar;
use super::topbar::TopBar;
use crate::gui::state::{ActiveModal, AppState, ServerStatus, TelemetrySnapshot};
use crate::gui::theme::{
    COLOR_BG_CANVAS, COLOR_BG_SIDEBAR, COLOR_TEXT_PRIMARY, FONT_UI, TEXT_UI, TOPBAR_HEIGHT,
};
use gpui::*;
use gpui_component::input::TextareaState;
use gpui_component::{h_flex, v_flex};
use std::path::PathBuf;
use std::time::Duration;

pub struct MainWindow {
    pub state: Entity<AppState>,
    pub input_dock: InputDock,
    pub edit_textarea: Entity<TextareaState>,
    pub prepare_modal: PrepareModal,
    pub runtime_modal: RuntimeModal,
    pub settings_modal: SettingsModal,
    pub personas_modal: PersonasModal,
    pub prev_settings_open: bool,
    pub needs_settings_sync: bool,
    pub focus_handle: FocusHandle,
    pub chat_scroll_handle: ScrollHandle,
}

impl MainWindow {
    pub fn new(state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input_dock = InputDock::new(window, cx);
        let edit_textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 10)
                .placeholder("Редактировать сообщение...")
        });
        let cfg = state.read(cx).cfg.clone();
        let prepare_modal = PrepareModal::new(&cfg);
        let runtime_modal = RuntimeModal::new(&state.read(cx).paths);
        let settings_modal = SettingsModal::new(&cfg, window, cx);
        let personas_modal = PersonasModal::new(window, cx);
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let bounds_dirty = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let bounds_last_change = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));

        let state_for_bounds = state.clone();
        let bounds_dirty_cb = std::sync::Arc::clone(&bounds_dirty);
        let bounds_last_cb = std::sync::Arc::clone(&bounds_last_change);
        cx.observe_window_bounds(window, move |_this, window, cx| {
            let wb = window.window_bounds();
            state_for_bounds.update(cx, |s, _cx| match wb {
                WindowBounds::Windowed(b) => {
                    let w = b.size.width / px(1.0);
                    let h = b.size.height / px(1.0);
                    let x = b.origin.x / px(1.0);
                    let y = b.origin.y / px(1.0);
                    if w >= 600.0 && h >= 400.0 {
                        s.cfg.ui.window_width = Some(w);
                        s.cfg.ui.window_height = Some(h);
                    }
                    if x > -3000.0 && y > -3000.0 {
                        s.cfg.ui.window_x = Some(x);
                        s.cfg.ui.window_y = Some(y);
                    }
                    s.cfg.ui.window_maximized = false;
                }
                WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => {
                    let w = b.size.width / px(1.0);
                    let h = b.size.height / px(1.0);
                    if w >= 600.0 && h >= 400.0 {
                        s.cfg.ui.window_width = Some(w);
                        s.cfg.ui.window_height = Some(h);
                    }
                    s.cfg.ui.window_maximized = true;
                }
            });
            if let Ok(mut ts) = bounds_last_cb.lock() {
                *ts = std::time::Instant::now();
            }
            bounds_dirty_cb.store(true, std::sync::atomic::Ordering::SeqCst);
        })
        .detach();

        let chat_scroll_handle = ScrollHandle::new();
        chat_scroll_handle.scroll_to_bottom();
        window.on_next_frame({
            let sh = chat_scroll_handle.clone();
            move |_, _| {
                sh.scroll_to_bottom();
            }
        });

        // Background channel & worker for exact debounced tokenization
        let (tokenize_tx, tokenize_worker_rx) =
            std::sync::mpsc::channel::<(String, u16, Option<String>, String)>();
        let (tokenize_result_tx, tokenize_result_rx) = std::sync::mpsc::channel::<(String, usize)>();
        std::thread::spawn(move || {
            while let Ok((mut host, mut port, mut api_key, text)) = tokenize_worker_rx.recv() {
                let mut latest_text = text;
                while let Ok((h, p, k, newer)) = tokenize_worker_rx.try_recv() {
                    host = h;
                    port = p;
                    api_key = k;
                    latest_text = newer;
                }
                if let Ok(count) = crate::chat::client::count_tokens_exact(
                    &host,
                    port,
                    api_key.as_deref(),
                    &latest_text,
                ) {
                    let _ = tokenize_result_tx.send((latest_text, count));
                }
            }
        });

        // Background channel & worker for non-blocking VRAM / RAM / spill telemetry
        let (vram_req_tx, vram_req_rx) = std::sync::mpsc::channel::<(Option<u32>, u64, u64)>();
        let (vram_res_tx, vram_res_rx) = std::sync::mpsc::channel::<TelemetrySnapshot>();
        std::thread::spawn(move || {
            while let Ok((mut srv_pid, mut spill_thresh, mut reserve_mib)) = vram_req_rx.recv() {
                while let Ok((p, t, r)) = vram_req_rx.try_recv() {
                    srv_pid = p;
                    spill_thresh = t;
                    reserve_mib = r;
                }
                let snap =
                    crate::gui::state::measure_vram_snapshot(srv_pid, spill_thresh, reserve_mib);
                if vram_res_tx.send(snap).is_err() {
                    break;
                }
            }
        });

        // Background channel & worker for contextual LLM chat title generation
        let (title_req_tx, title_req_rx) = std::sync::mpsc::channel::<(
            String,
            u16,
            Option<String>,
            PathBuf,
            String,
            String,
            bool,
        )>();
        let (title_res_tx, title_res_rx) = std::sync::mpsc::channel::<(PathBuf, String)>();
        std::thread::spawn(move || {
            while let Ok((
                host,
                port,
                api_key,
                path,
                user_msg,
                assistant_msg,
                supports_enable_thinking,
            )) = title_req_rx.recv()
            {
                if let Ok(title) = crate::chat::client::generate_session_title(
                    &host,
                    port,
                    api_key.as_deref(),
                    &user_msg,
                    &assistant_msg,
                    supports_enable_thinking,
                ) && title_res_tx.send((path, title)).is_err()
                {
                    break;
                }
            }
        });

        // Background channel & worker for session compaction (`/compact` and auto-threshold)
        let (compact_req_tx, compact_req_rx) = std::sync::mpsc::channel::<(
            String,
            u16,
            Option<String>,
            crate::gui::state::CompactRequest,
            bool,
        )>();
        let (compact_res_tx, compact_res_rx) =
            std::sync::mpsc::channel::<(PathBuf, usize, bool, Result<String, String>)>();
        std::thread::spawn(move || {
            while let Ok((host, port, api_key, req, supports_enable_thinking)) =
                compact_req_rx.recv()
            {
                let res = crate::chat::client::summarize_for_compaction(
                    &host,
                    port,
                    api_key.as_deref(),
                    req.previous_summary.as_deref(),
                    &req.transcript,
                    supports_enable_thinking,
                )
                .map_err(|e| e.to_string());
                if compact_res_tx
                    .send((req.path, req.covered_messages, req.manual, res))
                    .is_err()
                {
                    break;
                }
            }
        });

        // Background auto-update check on startup
        if state.read(cx).cfg.ui.auto_check_updates {
            state.update(cx, |s, _| {
                s.start_update_check();
            });
        }

        // Spawn background poller for stream events, token count and VRAM metrics
        let state_clone = state.clone();
        cx.spawn(async move |this, cx| {
            let mut last_vram_poll = std::time::Instant::now();
            let mut last_config_poll = std::time::Instant::now();
            let mut last_tokenize_poll = std::time::Instant::now();
            let mut last_tokenized_text = String::new();
            let mut last_chat_scroll_y = px(0.0);
            let mut was_server_running = false;
            let mut fast_poll = false;
            loop {
                let tick = if fast_poll {
                    Duration::from_millis(20)
                } else {
                    Duration::from_millis(120)
                };
                cx.background_executor().timer(tick).await;

                let poll_res = this.update(cx, |this_view, cx| {
                    let mut updated = false;

                    if bounds_dirty.load(std::sync::atomic::Ordering::SeqCst)
                        && bounds_last_change
                            .lock()
                            .is_ok_and(|ts| ts.elapsed() >= Duration::from_millis(600))
                    {
                        bounds_dirty.store(false, std::sync::atomic::Ordering::SeqCst);
                        state_clone.update(cx, |s, _| {
                            // Pull manual edits (e.g. [telegram]) from disk first,
                            // then re-apply the bounds already in memory so a
                            // plain save_config() never clobbers them.
                            let bounds = (
                                s.cfg.ui.window_width,
                                s.cfg.ui.window_height,
                                s.cfg.ui.window_x,
                                s.cfg.ui.window_y,
                                s.cfg.ui.window_maximized,
                            );
                            let _ = s.reload_config_if_changed();
                            s.cfg.ui.window_width = bounds.0;
                            s.cfg.ui.window_height = bounds.1;
                            s.cfg.ui.window_x = bounds.2;
                            s.cfg.ui.window_y = bounds.3;
                            s.cfg.ui.window_maximized = bounds.4;
                            let _ = s.save_config();
                        });
                    }

                    if this_view.runtime_modal.take_dirty() {
                        updated = true;
                    }

                    while let Ok((tok_text, count)) = tokenize_result_rx.try_recv() {
                        let cur = this_view.input_dock.textarea.read(cx).value().to_string();
                        if tok_text == cur {
                            state_clone.update(cx, |s, _| {
                                s.draft_tokens = Some(count);
                            });
                            updated = true;
                        }
                    }

                    if last_tokenize_poll.elapsed() >= Duration::from_millis(150) {
                        let cur_input = this_view.input_dock.textarea.read(cx).value().to_string();
                        if cur_input != last_tokenized_text {
                            last_tokenize_poll = std::time::Instant::now();
                            last_tokenized_text = cur_input.clone();
                            if cur_input.trim().is_empty() {
                                state_clone.update(cx, |s, _| {
                                    s.draft_tokens = Some(0);
                                });
                                updated = true;
                            } else {
                                let st = state_clone.read(cx);
                                if let ServerStatus::Running {
                                    ref host,
                                    port,
                                    ref api_key,
                                    ..
                                } = st.server_status
                                {
                                    let _ = tokenize_tx.send((
                                        host.clone(),
                                        port,
                                        (!api_key.is_empty()).then(|| api_key.clone()),
                                        cur_input,
                                    ));
                                } else {
                                    state_clone.update(cx, |s, _| {
                                        s.draft_tokens = None;
                                    });
                                    updated = true;
                                }
                            }
                        }
                    }

                    let is_running_now = matches!(
                        state_clone.read(cx).server_status,
                        ServerStatus::Running { .. }
                    );
                    if is_running_now && !was_server_running {
                        last_tokenized_text.clear();
                    }
                    was_server_running = is_running_now;

                    while let Ok(snap) = vram_res_rx.try_recv() {
                        state_clone.update(cx, |s, _| {
                            if s.vram.total_mib != snap.vram_total_mib
                                || s.vram.used_mib != snap.vram_used_mib
                                || s.vram.spill_mib != snap.vram_spill_mib
                                || s.vram.ram_total_mib != snap.ram_total_mib
                                || s.vram.ram_used_mib != snap.ram_used_mib
                            {
                                s.vram.total_mib = snap.vram_total_mib;
                                s.vram.used_mib = snap.vram_used_mib;
                                s.vram.spill_mib = snap.vram_spill_mib;
                                s.vram.ram_total_mib = snap.ram_total_mib;
                                s.vram.ram_used_mib = snap.ram_used_mib;
                                updated = true;
                            }
                        });
                    }

                    if last_vram_poll.elapsed() >= Duration::from_millis(500) {
                        last_vram_poll = std::time::Instant::now();
                        let st = state_clone.read(cx);
                        let srv_pid = match st.server_status {
                            ServerStatus::Running { pid, .. } => Some(pid),
                            _ => None,
                        };
                        let _ = vram_req_tx.send((
                            srv_pid,
                            st.cfg.vram.shared_spill_threshold_mib,
                            st.cfg.vram.reserve_mib,
                        ));
                    }

                    if last_config_poll.elapsed() >= Duration::from_millis(1000) {
                        last_config_poll = std::time::Instant::now();
                        let (reloaded, settings_is_open) =
                            state_clone.update(cx, |state, _cx| {
                                (state.reload_config_if_changed(), state.settings_open)
                            });
                        if reloaded {
                            if settings_is_open {
                                this_view.needs_settings_sync = true;
                            }
                            updated = true;
                        }
                    }

                    while let Ok((session_path, new_title)) = title_res_rx.try_recv() {
                        state_clone.update(cx, |s, _| {
                            s.apply_generated_title(&session_path, &new_title);
                        });
                        updated = true;
                    }

                    while let Ok((session_path, covered, manual, result)) = compact_res_rx.try_recv()
                    {
                        state_clone.update(cx, |s, _| {
                            s.apply_compaction_result(&session_path, covered, manual, result);
                        });
                        updated = true;
                    }

                    let offset_y = this_view.chat_scroll_handle.offset().y;
                    let max_offset_y = this_view.chat_scroll_handle.max_offset().y;
                    let is_near_bottom = (max_offset_y + offset_y) <= px(36.0);
                    let user_scrolled_up = offset_y > last_chat_scroll_y + px(2.0);
                    let user_scrolled_down = offset_y < last_chat_scroll_y - px(2.0);
                    last_chat_scroll_y = offset_y;

                    if this_view.personas_modal.poll_file_picker() {
                        updated = true;
                    }

                    state_clone.update(cx, |state, _cx| {
                        if this_view.input_dock.poll_file_picker(state) {
                            updated = true;
                        }

                        if user_scrolled_up {
                            state.stick_to_bottom = false;
                            state.needs_scroll_to_bottom = false;
                        } else if user_scrolled_down && is_near_bottom {
                            state.stick_to_bottom = true;
                        } else if !state.is_generating && !state.needs_scroll_to_bottom {
                            state.stick_to_bottom = is_near_bottom;
                        }

                        let prev_status = state.server_status.clone();
                        state.refresh_server_status();
                        if state.server_status != prev_status {
                            updated = true;
                        }

                        if state.poll_agent_events(is_near_bottom) {
                            updated = true;
                        }

                        if state.poll_update_events() {
                            updated = true;
                        }

                        if let Some((path, user_msg, assistant_msg)) =
                            state.pending_title_request.take()
                            && let ServerStatus::Running {
                                ref host,
                                port,
                                ref api_key,
                                ..
                            } = state.server_status
                        {
                            let supports_enable_thinking = state
                                .active_model_meta
                                .as_ref()
                                .is_none_or(|m| m.supports_enable_thinking);
                            let _ = title_req_tx.send((
                                host.clone(),
                                port,
                                (!api_key.is_empty()).then(|| api_key.clone()),
                                path,
                                user_msg,
                                assistant_msg,
                                supports_enable_thinking,
                            ));
                        }

                        if let Some(req) = state.pending_compact_request.take()
                            && let ServerStatus::Running {
                                ref host,
                                port,
                                ref api_key,
                                ..
                            } = state.server_status
                        {
                            let supports_enable_thinking = state
                                .active_model_meta
                                .as_ref()
                                .is_none_or(|m| m.supports_enable_thinking);
                            let _ = compact_req_tx.send((
                                host.clone(),
                                port,
                                (!api_key.is_empty()).then(|| api_key.clone()),
                                req,
                                supports_enable_thinking,
                            ));
                        }
                    });

                    if updated {
                        cx.notify();
                    }
                    let st = state_clone.read(cx);
                    st.is_generating
                        || st.is_compacting
                        || st.settings_open
                        || matches!(st.server_status, ServerStatus::Starting { .. })
                });

                match poll_res {
                    Ok(active) => fast_poll = active,
                    Err(_) => break,
                }
            }
        })
        .detach();

        Self {
            state,
            input_dock,
            edit_textarea,
            prepare_modal,
            runtime_modal,
            settings_modal,
            personas_modal,
            prev_settings_open: false,
            needs_settings_sync: false,
            focus_handle,
            chat_scroll_handle,
        }
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active_modal = self.state.read(cx).active_modal;
        let sidebar_open = self.state.read(cx).sidebar_open;
        let settings_open = self.state.read(cx).settings_open;
        let system_menu_open = self.state.read(cx).system_menu_open;
        let backdrop_img = {
            let st = self.state.read(cx);
            st.persona
                .avatar_bg_image
                .clone()
                .or_else(|| st.persona.avatar_image.clone())
        };

        let restored_input = self
            .state
            .update(cx, |s, _| s.pending_input_restore.take());
        if let Some(text) = restored_input {
            self.input_dock.textarea.update(cx, |t, cx| {
                t.set_value(text, window, cx);
            });
        }

        let should_scroll = self.state.update(cx, |s, _| {
            if s.needs_scroll_to_bottom {
                s.needs_scroll_to_bottom = false;
                s.stick_to_bottom
            } else {
                false
            }
        });
        if should_scroll {
            let sh = self.chat_scroll_handle.clone();
            let st = self.state.clone();
            window.on_next_frame(move |_, cx| {
                if st.read(cx).stick_to_bottom {
                    sh.scroll_to_bottom();
                }
            });
        }

        if settings_open && (!self.prev_settings_open || self.needs_settings_sync) {
            let (cfg_snap, models_snap, runtime_dir) = self.state.update(cx, |s, _| {
                if !self.prev_settings_open {
                    s.reload_config_if_changed();
                    s.rescan_models();
                }
                (
                    s.cfg.clone(),
                    s.available_models.clone(),
                    s.paths.runtime_dir(),
                )
            });
            if !self.prev_settings_open {
                self.runtime_modal.refresh_installed(&runtime_dir);
            }
            self.settings_modal
                .sync_from_state(&cfg_snap, &models_snap, window, cx);
            self.needs_settings_sync = false;
        }
        self.prev_settings_open = settings_open;

        let focus_handle = self.focus_handle.clone();
        let state_for_keys = self.state.clone();

        v_flex()
            .relative()
            .track_focus(&focus_handle)
            .size_full()
            .font_family(FONT_UI)
            .text_size(TEXT_UI)
            .bg(COLOR_BG_CANVAS)
            .text_color(COLOR_TEXT_PRIMARY)
            .children(backdrop_img.map(|bg_path| {
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .child(
                        img(bg_path)
                            .w_full()
                            .h_full()
                            .object_fit(ObjectFit::Cover)
                            .opacity(0.32),
                    )
                    .child(div().absolute().inset_0().bg(COLOR_BG_CANVAS.opacity(0.62)))
            }))
            .capture_key_down(move |event, _window, cx| {
                let key = event.keystroke.key.as_str();
                if key.eq_ignore_ascii_case("escape") || key.eq_ignore_ascii_case("esc") {
                    let has_modal = state_for_keys.read(cx).active_modal.is_some();
                    let is_settings = state_for_keys.read(cx).settings_open;
                    let is_sys_menu = state_for_keys.read(cx).system_menu_open;
                    if has_modal {
                        cx.stop_propagation();
                        state_for_keys.update(cx, |s, cx| {
                            s.active_modal = None;
                            cx.notify();
                        });
                    } else if is_sys_menu {
                        cx.stop_propagation();
                        state_for_keys.update(cx, |s, cx| {
                            s.system_menu_open = false;
                            cx.notify();
                        });
                    } else if is_settings {
                        cx.stop_propagation();
                        state_for_keys.update(cx, |s, cx| {
                            s.settings_open = false;
                            cx.notify();
                        });
                    } else if state_for_keys.read(cx).editing_turn.is_some() {
                        cx.stop_propagation();
                        state_for_keys.update(cx, |s, cx| {
                            s.cancel_editing_turn();
                            cx.notify();
                        });
                    }
                }
            })
            .child(TopBar::render(&self.state, window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .children(if sidebar_open {
                        Some(Sidebar::render(&self.state, window, cx))
                    } else {
                        None
                    })
                    .child(if settings_open {
                        v_flex()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .child(self.settings_modal.render(
                                &self.state,
                                &mut self.runtime_modal,
                                window,
                                cx,
                            ))
                    } else {
                        v_flex()
                            .flex_1()
                            .h_full()
                            .overflow_hidden()
                            .child(ChatView::render(
                                &self.state,
                                &self.chat_scroll_handle,
                                &self.edit_textarea,
                                window,
                                cx,
                            ))
                            .child(self.input_dock.render(&self.state, window, cx))
                    }),
            )
            .children(active_modal.map(|modal| {
                div()
                    .id("modal-backdrop")
                    .absolute()
                    .inset_0()
                    .bg(COLOR_BG_SIDEBAR.opacity(0.84))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_default()
                    .capture_key_down({
                        let state_entity = self.state.clone();
                        move |event, _window, cx| {
                            let key = event.keystroke.key.as_str();
                            if key.eq_ignore_ascii_case("escape") || key.eq_ignore_ascii_case("esc")
                            {
                                cx.stop_propagation();
                                state_entity.update(cx, |s, cx| {
                                    s.active_modal = None;
                                    cx.notify();
                                });
                            }
                        }
                    })
                    .on_mouse_down(MouseButton::Left, {
                        let state_entity = self.state.clone();
                        move |_, _, cx| {
                            state_entity.update(cx, |s, cx| {
                                s.active_modal = None;
                                cx.notify();
                            });
                        }
                    })
                    .child(
                        div()
                            .id("modal-card-wrapper")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(|_, _, cx| {
                                cx.stop_propagation();
                            })
                            .child(match modal {
                                ActiveModal::Prepare => self
                                    .prepare_modal
                                    .render(&self.state, window, cx)
                                    .into_any_element(),
                                ActiveModal::Models => {
                                    ModelsModal::render(&self.state, window, cx).into_any_element()
                                }
                                ActiveModal::Personas => self
                                    .personas_modal
                                    .render(&self.state, window, cx)
                                    .into_any_element(),
                            }),
                    )
            }))
            .children(system_menu_open.then(|| {
                let popover = {
                    let st_snap = self.state.read(cx);
                    TopBar::render_system_menu_popover(&self.state, st_snap)
                };
                div()
                    .id("system-menu-backdrop")
                    .absolute()
                    .inset_0()
                    .on_mouse_down(MouseButton::Left, {
                        let state_entity = self.state.clone();
                        move |_, _, cx| {
                            state_entity.update(cx, |s, cx| {
                                s.system_menu_open = false;
                                cx.notify();
                            });
                        }
                    })
                    .child(
                        div()
                            .absolute()
                            .top(TOPBAR_HEIGHT + px(6.0))
                            .right(px(110.0))
                            .child(popover),
                    )
            }))
    }
}
