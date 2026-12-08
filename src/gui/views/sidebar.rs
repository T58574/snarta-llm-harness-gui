use crate::gui::anim::avatar::render_sidebar_avatar;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{
    COLOR_BG_ELEVATED, COLOR_BG_SIDEBAR, COLOR_BORDER_SUBTLE, COLOR_TEXT_MUTED,
    COLOR_TEXT_PRIMARY, COLOR_TEXT_SUBTLE, SIDEBAR_WIDTH, TEXT_META, TEXT_UI,
};
use gpui::InteractiveElement as _;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{Sizable, Size, h_flex, v_flex};

pub struct Sidebar;

impl Sidebar {
    pub fn render(
        state_entity: &Entity<AppState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let state = state_entity.read(cx);
        let active_path = state.session.path.clone();
        let sessions = state.sessions_list.clone();
        let settings_open = state.settings_open;
        let persona = state.persona.clone();
        let is_generating = state.is_generating;
        let pending_delete = state.pending_delete_session.clone();
        let current_cwd = state.paths.cwd.clone();
        let (cwd_name, cwd_parent) = format_workspace_labels(&current_cwd);

        v_flex()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .border_r_1()
            .border_color(COLOR_BORDER_SUBTLE)
            .bg(COLOR_BG_SIDEBAR)
            .px_3()
            .py_3()
            .gap_3()
            .child(render_sidebar_avatar(&persona, is_generating, state_entity))
            .child(
                Button::new("new-session-btn")
                    .primary()
                    .w_full()
                    .with_size(Size::Medium)
                    .icon(icons::plus())
                    .label("Новая сессия")
                    .on_click({
                        let state_entity = state_entity.clone();
                        move |_, _, cx| {
                            state_entity.update(cx, |s, cx| {
                                s.settings_open = false;
                                s.pending_delete_session = None;
                                s.create_new_session();
                                cx.notify();
                            });
                        }
                    }),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(
                        div()
                            .text_size(TEXT_META)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(COLOR_TEXT_MUTED)
                            .px_2()
                            .child("Рабочая папка"),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_1p5()
                            .px_2p5()
                            .py_2()
                            .rounded_lg()
                            .bg(COLOR_BG_ELEVATED.opacity(0.65))
                            .border_1()
                            .border_color(COLOR_BORDER_SUBTLE)
                            .hover(|s| s.bg(COLOR_BG_ELEVATED))
                            .child(
                                h_flex()
                                    .id("sidebar-pick-workspace-dir")
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap_2()
                                    .cursor_pointer()
                                    .on_click({
                                        let state_entity = state_entity.clone();
                                        move |_, _, cx| {
                                            let rx = cx.prompt_for_paths(PathPromptOptions {
                                                files: false,
                                                directories: true,
                                                multiple: false,
                                                prompt: Some(
                                                    "Выберите рабочую папку проекта".into(),
                                                ),
                                            });
                                            let state_entity = state_entity.clone();
                                            cx.spawn(async move |cx| {
                                                if let Ok(Ok(Some(mut paths))) = rx.await
                                                    && let Some(dir) = paths.pop()
                                                {
                                                    let _ = cx.update(|cx| {
                                                        state_entity.update(cx, |s, cx| {
                                                            if let Err(e) =
                                                                s.set_working_dir(dir, true)
                                                            {
                                                                s.status_notice = Some(format!(
                                                                    "Ошибка выбора папки: {e}"
                                                                ));
                                                            }
                                                            cx.notify();
                                                        });
                                                    });
                                                }
                                            })
                                            .detach();
                                        }
                                    })
                                    .child(
                                        icons::folder()
                                            .size(px(14.0))
                                            .text_color(COLOR_TEXT_SUBTLE),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(TEXT_UI)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(COLOR_TEXT_PRIMARY)
                                                    .child(cwd_name),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .truncate()
                                                    .text_size(TEXT_META)
                                                    .text_color(COLOR_TEXT_MUTED)
                                                    .child(cwd_parent),
                                            ),
                                    ),
                            )
                            .child(
                                Button::new("sidebar-open-cwd-explorer")
                                    .ghost()
                                    .with_size(Size::XSmall)
                                    .icon(icons::folder_open())
                                    .on_click({
                                        let cwd = current_cwd.clone();
                                        move |_, _, _| {
                                            crate::vision::open_in_explorer(&cwd);
                                        }
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .text_size(TEXT_META)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(COLOR_TEXT_MUTED)
                    .px_2()
                    .pt_1()
                    .child("Сессии"),
            )
            .child(
                v_flex()
                    .id("sessions-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .gap_1()
                    .children(if sessions.is_empty() {
                        vec![
                            div()
                                .px_2()
                                .py_3()
                                .text_size(TEXT_META)
                                .text_color(COLOR_TEXT_MUTED)
                                .child("Диалогов пока нет")
                                .into_any_element(),
                        ]
                    } else {
                        sessions
                            .into_iter()
                            .map(|item| {
                                let is_active = item.path == active_path && !settings_open;
                                let item_path = item.path.clone();
                                let item_title = item.title.clone();
                                let count = item.message_count;

                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .px_2p5()
                                    .py_2()
                                    .gap_2()
                                    .rounded_lg()
                                    .bg(if is_active {
                                        COLOR_BG_ELEVATED
                                    } else {
                                        hsla(0.0, 0.0, 0.0, 0.0)
                                    })
                                    .hover(|s| s.bg(COLOR_BG_ELEVATED))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, {
                                                let state_entity = state_entity.clone();
                                                let path = item_path.clone();
                                                move |_, _, cx| {
                                                    state_entity.update(cx, |s, cx| {
                                                        s.settings_open = false;
                                                        s.pending_delete_session = None;
                                                        s.switch_session(&path);
                                                        cx.notify();
                                                    });
                                                }
                                            })
                                            .child(
                                                v_flex()
                                                    .w_full()
                                                    .overflow_hidden()
                                                    .gap_0p5()
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .truncate()
                                                            .text_size(TEXT_UI)
                                                            .font_weight(if is_active {
                                                                FontWeight::MEDIUM
                                                            } else {
                                                                FontWeight::NORMAL
                                                            })
                                                            .text_color(if is_active {
                                                                COLOR_TEXT_PRIMARY
                                                            } else {
                                                                COLOR_TEXT_SUBTLE
                                                            })
                                                            .child(item_title),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(TEXT_META)
                                                            .text_color(COLOR_TEXT_MUTED)
                                                            .child(format_msg_count(count)),
                                                    ),
                                            ),
                                    )
                                    .child({
                                        let is_confirming =
                                            pending_delete.as_ref() == Some(&item_path);
                                        if is_confirming {
                                            Button::new(format!("del-confirm-{}", item.id))
                                                .danger()
                                                .with_size(Size::XSmall)
                                                .label("Удалить")
                                                .on_click({
                                                    let state_entity = state_entity.clone();
                                                    let path = item_path;
                                                    move |_, _, cx| {
                                                        state_entity.update(cx, |s, cx| {
                                                            s.pending_delete_session = None;
                                                            s.delete_session(&path);
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .into_any_element()
                                        } else {
                                            Button::new(format!("del-{}", item.id))
                                                .ghost()
                                                .with_size(Size::XSmall)
                                                .icon(icons::trash())
                                                .on_click({
                                                    let state_entity = state_entity.clone();
                                                    let path = item_path;
                                                    move |_, _, cx| {
                                                        state_entity.update(cx, |s, cx| {
                                                            s.pending_delete_session =
                                                                Some(path.clone());
                                                            cx.notify();
                                                        });
                                                    }
                                                })
                                                .into_any_element()
                                        }
                                    })
                                    .into_any_element()
                            })
                            .collect()
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .pt_2p5()
                    .border_t_1()
                    .border_color(COLOR_BORDER_SUBTLE)
                    .child({
                        let btn = Button::new("sidebar-settings-btn")
                            .w_full()
                            .with_size(Size::Medium)
                            .icon(icons::settings())
                            .label("Настройки")
                            .on_click({
                                let state_entity = state_entity.clone();
                                move |_, _, cx| {
                                    state_entity.update(cx, |s, cx| {
                                        s.settings_open = !s.settings_open;
                                        cx.notify();
                                    });
                                }
                            });
                        if settings_open {
                            btn.secondary().outline()
                        } else {
                            btn.ghost()
                        }
                    }),
            )
    }
}

fn format_msg_count(n: usize) -> String {
    let rem100 = n % 100;
    let rem10 = n % 10;
    let word = if (11..=14).contains(&rem100) {
        "сообщений"
    } else if rem10 == 1 {
        "сообщение"
    } else if (2..=4).contains(&rem10) {
        "сообщения"
    } else {
        "сообщений"
    };
    format!("{n} {word}")
}

fn format_workspace_labels(cwd: &std::path::Path) -> (String, String) {
    let full = cwd.to_string_lossy().into_owned();
    let name = cwd
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| full.clone());
    let parent = cwd
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or(full);
    (name, parent)
}
