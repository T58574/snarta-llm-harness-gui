use super::*;
use crate::chat::engine::{ActiveAgentStream, AgentEvent};
use crate::chat::session::{ChatTurn, ToolTrace};

fn make_test_temp_dir(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("snarta_gui_test_{tag}_{nanos}"));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

#[core::prelude::v1::test]
fn app_state_initializes_and_switches_persona() {
    let dir = make_test_temp_dir("app_state");
    let paths = AppPaths::resolve_from(&dir, None);
    paths.ensure_dirs().unwrap();

    let cfg = Config::default();
    let logger = Logger::new(paths.snarta_log_file(), 1024 * 1024);

    let mut state = AppState::new(paths, cfg, logger);
    assert_eq!(state.persona.name, "default");
    assert!(state.session.turns.is_empty());
    assert_eq!(state.server_status, ServerStatus::Stopped);

    state.create_new_session();
    assert!(state.session.id.starts_with("s_"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[core::prelude::v1::test]
fn settings_modal_state_activation() {
    let dir = make_test_temp_dir("settings_modal");
    let paths = AppPaths::resolve_from(&dir, None);
    paths.ensure_dirs().unwrap();

    let cfg = Config::default();
    let logger = Logger::new(paths.snarta_log_file(), 1024 * 1024);

    let mut state = AppState::new(paths, cfg, logger);
    assert_eq!(state.active_modal, None);
    assert!(!state.settings_open);

    state.settings_open = true;
    assert!(state.settings_open);

    state.settings_open = false;
    assert!(!state.settings_open);

    let _ = std::fs::remove_dir_all(&dir);
}

#[core::prelude::v1::test]
fn app_state_server_lifecycle_and_send_message_notice() {
    let dir = make_test_temp_dir("app_state_server");
    let paths = AppPaths::resolve_from(&dir, None);
    paths.ensure_dirs().unwrap();

    let cfg = Config::default();
    let logger = Logger::new(paths.snarta_log_file(), 1024 * 1024);

    let mut state = AppState::new(paths, cfg, logger);
    assert_eq!(state.server_status, ServerStatus::Stopped);

    // When no active model is selected and send_message is invoked
    state.active_model_meta = None;
    state.send_message("Привет".to_string());
    assert_eq!(state.session.turns.len(), 1);
    assert!(state.session.turns[0]
        .content
        .contains("Сервер llama.cpp выключен"));

    // Test stop_server transitions status to Stopped
    state.server_status = ServerStatus::Error("Test error".to_string());
    state.stop_server();
    assert_eq!(state.server_status, ServerStatus::Stopped);

    let _ = std::fs::remove_dir_all(&dir);
}

#[core::prelude::v1::test]
fn app_state_cancel_generation_and_scroll_flag() {
    let dir = make_test_temp_dir("app_state_tool");
    let paths = AppPaths::resolve_from(&dir, None);
    paths.ensure_dirs().unwrap();

    let cfg = Config::default();
    let logger = Logger::new(paths.snarta_log_file(), 1024 * 1024);

    let mut state = AppState::new(paths, cfg, logger);
    assert!(state.needs_scroll_to_bottom);

    state.needs_scroll_to_bottom = false;
    state.create_new_session();
    assert!(state.needs_scroll_to_bottom);

    state.is_generating = true;
    state.streaming_content = "Draft response".to_string();
    state.streaming_reasoning = "Thinking about test".to_string();
    state.streaming_tools.push(ToolTrace {
        name: "list_files".to_string(),
        arguments: "{}".to_string(),
        output: "test output".to_string(),
    });

    state.cancel_generation();
    assert!(!state.is_generating);
    assert!(state.streaming_content.is_empty());
    assert!(state.streaming_reasoning.is_empty());
    assert!(state.streaming_tools.is_empty());
    assert_eq!(state.session.turns.len(), 1);
    assert_eq!(state.session.turns[0].content, "Draft response");
    assert_eq!(state.session.turns[0].tool_traces.len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

#[core::prelude::v1::test]
fn app_state_poll_agent_events_drains_and_commits() {
    let dir = make_test_temp_dir("app_state_events");
    let paths = AppPaths::resolve_from(&dir, None);
    paths.ensure_dirs().unwrap();

    let cfg = Config::default();
    let logger = Logger::new(paths.snarta_log_file(), 1024 * 1024);

    let mut state = AppState::new(paths, cfg, logger);
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));

    state.is_generating = true;
    state.active_stream = Some(ActiveAgentStream { rx, cancel });

    tx.send(AgentEvent::StepStarted { step_idx: 0 }).unwrap();
    tx.send(AgentEvent::ContentDelta {
        step_idx: 0,
        delta: "Chunk 1".to_string(),
    })
    .unwrap();
    tx.send(AgentEvent::ToolStarted {
        step_idx: 0,
        call_idx: 0,
        name: "list_files".to_string(),
        arguments: "{}".to_string(),
    })
    .unwrap();
    tx.send(AgentEvent::ToolFinished {
        step_idx: 0,
        call_idx: 0,
        name: "list_files".to_string(),
        arguments: "{}".to_string(),
        output: "file1.txt".to_string(),
    })
    .unwrap();
    tx.send(AgentEvent::UsageUpdate {
        prompt_tokens: Some(4200),
        completion_tokens: Some(150),
        gen_tps: 32.5,
    })
    .unwrap();

    let updated = state.poll_agent_events(true);
    assert!(updated);
    assert_eq!(state.streaming_content, "Chunk 1");
    assert_eq!(state.streaming_tools.len(), 1);
    assert_eq!(state.streaming_tools[0].output, "file1.txt");
    assert_eq!(state.workspace.used_ctx, 4350);
    assert_eq!(state.vram.tps, 32.5);

    // Complete the turn
    tx.send(AgentEvent::TurnComplete {
        turn: ChatTurn {
            role: "assistant".to_string(),
            content: "Final answer".to_string(),
            reasoning: None,
            gen_tps: Some(30.0),
            duration_secs: Some(1.0),
            tokens: Some(40),
            image: None,
            images: Vec::new(),
            tool_traces: Vec::new(),
            steps: Vec::new(),
        },
        gen_tps: 30.0,
        prompt_tokens: Some(10),
        completion_tokens: Some(40),
    })
    .unwrap();

    let finished = state.poll_agent_events(true);
    assert!(finished);
    assert!(!state.is_generating);
    assert!(state.active_stream.is_none());
    assert_eq!(state.session.turns.len(), 1);
    assert_eq!(state.session.turns[0].content, "Final answer");

    let _ = std::fs::remove_dir_all(&dir);
}

#[core::prelude::v1::test]
fn app_state_rollback_edit_scroll_and_auto_title() {
    let dir = make_test_temp_dir("app_state_features");
    let paths = AppPaths::resolve_from(&dir, None);
    paths.ensure_dirs().unwrap();

    let cfg = Config::default();
    let logger = Logger::new(paths.snarta_log_file(), 1024 * 1024);

    let mut state = AppState::new(paths, cfg, logger);

    // 1. Creating a new session immediately persists it and displays it in sessions_list
    state.create_new_session();
    assert_eq!(state.sessions_list.len(), 1);
    assert_eq!(state.session.title, "Новый чат");

    // Populate a 4-turn conversation
    state
        .session
        .append_turn("user", "Привет", None, None, None, None)
        .unwrap();
    state
        .session
        .append_turn("assistant", "Привет! Чем помочь?", None, None, None, None)
        .unwrap();
    state
        .session
        .append_turn("user", "Расскажи про Rust", None, None, None, None)
        .unwrap();
    state
        .session
        .append_turn("assistant", "Rust — системный язык.", None, None, None, None)
        .unwrap();

    // 2. Editing an assistant turn updates it in-place
    state.commit_edited_turn(1, "Обновлённый ответ".to_string());
    assert_eq!(state.session.turns.len(), 4);
    assert_eq!(state.session.turns[1].content, "Обновлённый ответ");

    // 3. Rollback to an assistant turn keeps 0..=idx
    state.rollback_to_turn(1);
    assert_eq!(state.session.turns.len(), 2);
    assert_eq!(state.session.turns[1].content, "Обновлённый ответ");

    // 4. Rollback to a user turn removes idx.. and restores text for input dock
    state.rollback_to_turn(0);
    assert!(state.session.turns.is_empty());
    assert_eq!(state.pending_input_restore.as_deref(), Some("Привет"));

    // 5. Auto-scroll stays detached when stick_to_bottom is false
    state.stick_to_bottom = false;
    state.needs_scroll_to_bottom = false;
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    state.is_generating = true;
    state.active_stream = Some(ActiveAgentStream { rx, cancel });
    state
        .session
        .append_turn("user", "Как дела?", None, None, None, None)
        .unwrap();
    tx.send(AgentEvent::ContentDelta {
        step_idx: 0,
        delta: "Отлично".to_string(),
    })
    .unwrap();
    assert!(state.poll_agent_events(true));
    assert!(!state.needs_scroll_to_bottom);

    // 6. Completing the first user+assistant exchange queues contextual title generation
    tx.send(AgentEvent::TurnComplete {
        turn: ChatTurn {
            role: "assistant".to_string(),
            content: "Отлично, спасибо!".to_string(),
            reasoning: None,
            gen_tps: Some(25.0),
            duration_secs: None,
            tokens: Some(10),
            image: None,
            images: Vec::new(),
            tool_traces: Vec::new(),
            steps: Vec::new(),
        },
        gen_tps: 25.0,
        prompt_tokens: Some(12),
        completion_tokens: Some(10),
    })
    .unwrap();
    assert!(state.poll_agent_events(true));
    assert!(!state.needs_scroll_to_bottom);
    let req = state.pending_title_request.take();
    assert!(req.is_some());
    let (path, u, a) = req.unwrap();
    assert_eq!(u, "Как дела?");
    assert_eq!(a, "Отлично, спасибо!");

    // 7. Applying generated title updates active session and sidebar list
    state.apply_generated_title(&path, "Дружеское приветствие");
    assert_eq!(state.session.title, "Дружеское приветствие");
    assert_eq!(state.sessions_list[0].title, "Дружеское приветствие");

    let _ = std::fs::remove_dir_all(&dir);
}

#[core::prelude::v1::test]
fn app_state_default_working_dir_initializes_persists_and_resets_on_new_session() {
    let dir = make_test_temp_dir("working_dir");
    let project_a = dir.join("project_a");
    let project_b = dir.join("project_b");
    let subdir = project_b.join("sub");
    std::fs::create_dir_all(&project_a).unwrap();
    std::fs::create_dir_all(&subdir).unwrap();

    let paths = AppPaths::resolve_from(&dir, None);
    paths.ensure_dirs().unwrap();
    let mut cfg = Config::default();
    cfg.default_working_dir = Some(project_a.to_string_lossy().into_owned());
    let logger = Logger::new(paths.snarta_log_file(), 1024 * 1024);

    // 1. AppState::new spawns in cfg.default_working_dir
    let mut state = AppState::new(paths.clone(), cfg, logger);
    assert_eq!(state.paths.cwd, project_a);

    // 2. set_working_dir switches cwd and persists default_working_dir to snarta.toml
    state.set_working_dir(project_b.clone(), true).unwrap();
    assert_eq!(state.paths.cwd, project_b);
    assert_eq!(
        state.cfg.default_working_dir.as_deref(),
        Some(project_b.to_string_lossy().as_ref())
    );
    let (reloaded, _) = Config::load_or_create(&paths.config_file()).unwrap();
    assert_eq!(reloaded.default_working_dir, state.cfg.default_working_dir);

    // 3. Simulated agent change_dir into subdir, then create_new_session resets back to project_b
    state.paths.cwd = subdir.clone();
    state.create_new_session();
    assert_eq!(state.paths.cwd, project_b);

    // 4. Rejects nonexistent directory
    assert!(state.set_working_dir(dir.join("missing_dir"), true).is_err());

    let _ = std::fs::remove_dir_all(&dir);
}
