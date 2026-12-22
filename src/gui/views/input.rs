use crate::gui::commands::COMMANDS;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{
    CHAT_MAX_WIDTH, COLOR_BG_ELEVATED, COLOR_BG_INPUT, COLOR_BORDER, COLOR_TEXT_MUTED,
    COLOR_TEXT_PRIMARY, COLOR_TEXT_SUBTLE, TEXT_BODY, TEXT_META,
};
use crate::vision;
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Enter, Paste, Textarea, TextareaState};
use gpui_component::{Sizable, Size, h_flex, v_flex};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};

pub struct InputDock {
    pub textarea: Entity<TextareaState>,
    pub file_pick_tx: Sender<PathBuf>,
    pub file_pick_rx: Receiver<PathBuf>,
}

impl InputDock {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let textarea = cx.new(|cx| {
            TextareaState::new(window, cx)
                .submit_on_enter(true)
                .auto_grow(1, 8)
                .placeholder("Напишите сообщение…")
        });
        let (file_pick_tx, file_pick_rx) = mpsc::channel();
        Self {
            textarea,
            file_pick_tx,
            file_pick_rx,
        }
    }

    pub fn poll_file_picker(&mut self, state: &mut AppState) -> bool {
        let mut changed = false;
        while let Ok(path) = self.file_pick_rx.try_recv() {
            match vision::load_image_file(&path) {
                Ok(_) => {
                    state.attached_images.push(path);
                    changed = true;
                }
                Err(e) => {
                    let prefix = state.strs().pick("Ошибка загрузки изображения", "Failed to load image");
                    state.status_notice = Some(format!("{prefix}: {e}"));
                    changed = true;
                }
            }
        }
        changed
    }

    pub fn render(
        &mut self,
        state_entity: &Entity<AppState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        let state = state_entity.read(cx);
        let tr = state.strs();
        let is_generating = state.is_generating;
        let attached = state.attached_images.clone();
        let status_notice = state.status_notice.clone();

        let current_text = self.textarea.read(cx).value().to_string();
        let is_slash_cmd = current_text.starts_with('/');
        let matching_commands = if is_slash_cmd {
            let q = current_text.trim();
            COMMANDS
                .iter()
                .filter(|c| {
                    c.name.starts_with(q)
                        || q == "/"
                        || c.aliases.iter().any(|a| a.starts_with(q))
                })
                .take(6)
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };

        v_flex()
            .w_full()
            .px_8()
            .pb_5()
            .pt_2()
            .child(
                v_flex()
                    .w_full()
                    .max_w(CHAT_MAX_WIDTH)
                    .mx_auto()
                    .gap_2p5()
                    .children(status_notice.map(|notice| {
                        h_flex()
                            .w_full()
                            .px_3()
                            .py_2()
                            .rounded_lg()
                            .bg(COLOR_BG_ELEVATED)
                            .border_1()
                            .border_color(COLOR_BORDER)
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(TEXT_META)
                                    .text_color(COLOR_TEXT_SUBTLE)
                                    .child(notice),
                            )
                            .child(
                                Button::new("dismiss-notice-btn")
                                    .ghost()
                                    .with_size(Size::XSmall)
                                    .icon(icons::close())
                                    .on_click({
                                        let state_entity = state_entity.clone();
                                        move |_, _, cx| {
                                            state_entity.update(cx, |s, cx| {
                                                s.status_notice = None;
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                    }))
                    .children((!matching_commands.is_empty()).then(|| {
                        h_flex()
                            .w_full()
                            .gap_1p5()
                            .items_center()
                            .flex_wrap()
                            .pb_1()
                            .children(matching_commands.into_iter().map(|cmd| {
                                Button::new(format!("slash-sug-{}", cmd.name))
                                    .ghost()
                                    .with_size(Size::Small)
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(COLOR_TEXT_PRIMARY)
                                                    .child(cmd.name),
                                            )
                                            .child(
                                                div()
                                                    .text_size(TEXT_META)
                                                    .text_color(COLOR_TEXT_MUTED)
                                                    .child(cmd.description),
                                            ),
                                    )
                                    .on_click({
                                        let textarea = self.textarea.clone();
                                        let name = cmd.name;
                                        move |_, window, cx| {
                                            textarea.update(cx, |t, cx| {
                                                t.set_value(format!("{name} "), window, cx);
                                            });
                                        }
                                    })
                            }))
                    }))
                    .children((!attached.is_empty()).then(|| {
                        h_flex()
                            .gap_2()
                            .items_center()
                            .flex_wrap()
                            .children(attached.into_iter().enumerate().map(|(idx, path)| {
                                let fname = path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_string();
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .p_1p5()
                                    .rounded_lg()
                                    .bg(COLOR_BG_ELEVATED)
                                    .border_1()
                                    .border_color(COLOR_BORDER)
                                    .text_size(TEXT_META)
                                    .child(
                                        img(path.clone())
                                            .w(px(44.0))
                                            .h(px(44.0))
                                            .rounded_sm()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                    .child(
                                        div()
                                            .max_w(px(180.0))
                                            .truncate()
                                            .text_color(COLOR_TEXT_PRIMARY)
                                            .child(fname),
                                    )
                                    .child(
                                        Button::new(format!("remove-img-{}", idx))
                                            .ghost()
                                            .with_size(Size::XSmall)
                                            .icon(icons::close())
                                            .on_click({
                                                let state_entity = state_entity.clone();
                                                move |_, _, cx| {
                                                    state_entity.update(cx, |s, cx| {
                                                        if idx < s.attached_images.len() {
                                                            s.attached_images.remove(idx);
                                                            cx.notify();
                                                        }
                                                    });
                                                }
                                            }),
                                    )
                            }))
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2p5()
                            .px_3()
                            .py_2p5()
                            .rounded_2xl()
                            .bg(COLOR_BG_INPUT)
                            .border_1()
                            .border_color(COLOR_BORDER)
                            .child(
                                Button::new("attach-image-btn")
                                    .ghost()
                                    .with_size(Size::Medium)
                                    .icon(icons::plus())
                                    .on_click({
                                        let tx = self.file_pick_tx.clone();
                                        move |_, _, _cx| {
                                            let tx = tx.clone();
                                            std::thread::spawn(move || {
                                                if let Some(p) = vision::pick_image_file_dialog() {
                                                    let _ = tx.send(p);
                                                }
                                            });
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(TEXT_BODY)
                                    .capture_action({
                                        let state_entity = state_entity.clone();
                                        move |_: &Paste, _window, cx| {
                                            let dir =
                                                state_entity.read(cx).paths.attachments_dir();
                                            if let Ok(Some(saved)) =
                                                vision::read_clipboard_image(&dir)
                                            {
                                                state_entity.update(cx, |s, cx| {
                                                    s.attached_images.push(saved.path);
                                                    cx.notify();
                                                });
                                                return;
                                            }
                                            cx.propagate();
                                        }
                                    })
                                    .on_action({
                                        let state_entity = state_entity.clone();
                                        let textarea = self.textarea.clone();
                                        move |action: &Enter, window, cx| {
                                            if !action.shift {
                                                send_input_message(
                                                    &textarea,
                                                    &state_entity,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }
                                    })
                                    .capture_key_down({
                                        let state_entity = state_entity.clone();
                                        let textarea = self.textarea.clone();
                                        move |event, window, cx| {
                                            let key = event.keystroke.key.as_str();
                                            let is_ctrl = event.keystroke.modifiers.control
                                                || event.keystroke.modifiers.platform;
                                            let is_v = key.eq_ignore_ascii_case("v")
                                                || key == "м"
                                                || key == "М"
                                                || event.keystroke.key_char.as_deref()
                                                    == Some("м")
                                                || event.keystroke.key_char.as_deref()
                                                    == Some("v");

                                            if is_ctrl && is_v {
                                                let dir = state_entity
                                                    .read(cx)
                                                    .paths
                                                    .attachments_dir();
                                                if let Ok(Some(saved)) =
                                                    vision::read_clipboard_image(&dir)
                                                {
                                                    cx.stop_propagation();
                                                    state_entity.update(cx, |s, cx| {
                                                        s.attached_images.push(saved.path);
                                                        cx.notify();
                                                    });
                                                    return;
                                                }
                                            }

                                            if (key.eq_ignore_ascii_case("enter") || key == "\r")
                                                && !event.keystroke.modifiers.shift
                                            {
                                                cx.stop_propagation();
                                                send_input_message(
                                                    &textarea,
                                                    &state_entity,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }
                                    })
                                    .child(Textarea::new(&self.textarea).bordered(false)),
                            )
                            .child(if is_generating {
                                Button::new("stop-btn")
                                    .danger()
                                    .with_size(Size::Medium)
                                    .icon(icons::square_stop())
                                    .label(tr.stop())
                                    .on_click({
                                        let state_entity = state_entity.clone();
                                        move |_, _, cx| {
                                            state_entity.update(cx, |s, cx| {
                                                s.cancel_generation();
                                                cx.notify();
                                            });
                                        }
                                    })
                            } else {
                                Button::new("send-btn")
                                    .primary()
                                    .with_size(Size::Medium)
                                    .icon(icons::send())
                                    .label(tr.send())
                                    .on_click({
                                        let state_entity = state_entity.clone();
                                        let textarea = self.textarea.clone();
                                        move |_, window, cx| {
                                            send_input_message(
                                                &textarea,
                                                &state_entity,
                                                window,
                                                cx,
                                            );
                                        }
                                    })
                            }),
                    ),
            )
    }
}

fn send_input_message(
    textarea: &Entity<TextareaState>,
    state_entity: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) {
    let text = textarea.read(cx).value().to_string();
    if !text.trim().is_empty() || !state_entity.read(cx).attached_images.is_empty() {
        textarea.update(cx, |t, cx| {
            t.clean(window, cx);
        });
        state_entity.update(cx, |s, cx| {
            s.send_message(text);
            cx.notify();
        });
    }
}
