use crate::chat::session::ToolTrace;
use crate::gui::state::AppState;
use crate::gui::theme::{
    COLOR_BG_ELEVATED, COLOR_BORDER, COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY, TEXT_BODY, TEXT_META,
    TEXT_UI,
};
use gpui::*;
use gpui_component::button::Button;
use gpui_component::{Sizable, Size, h_flex, v_flex};
use serde_json::Value;

/// Renders a clean bordered context-change block for `ask_user` (genuinely requests user decision).
pub fn render_ask_user(
    trace: &ToolTrace,
    is_streaming: bool,
    state_entity: &Entity<AppState>,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    let args: Value = serde_json::from_str(&trace.arguments).unwrap_or(Value::Null);

    let question = args
        .get("question")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let options: Vec<String> = args
        .get("options")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(|s| s.trim().to_string()))
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let container = v_flex()
        .w_full()
        .min_w_0()
        .p_4()
        .my_1()
        .rounded_xl()
        .bg(COLOR_BG_ELEVATED)
        .border_1()
        .border_color(COLOR_BORDER)
        .gap_3();

    let header = h_flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(TEXT_META)
                .font_weight(FontWeight::MEDIUM)
                .text_color(COLOR_TEXT_MUTED)
                .child("Нужен ваш выбор"),
        )
        .children(is_streaming.then(|| {
            div()
                .text_size(TEXT_META)
                .text_color(COLOR_TEXT_MUTED)
                .child("Формирование…")
        }));

    let card = container.child(header);

    let Some(q_text) = question else {
        return card
            .child(
                div()
                    .text_size(TEXT_UI)
                    .text_color(COLOR_TEXT_MUTED)
                    .child(if is_streaming {
                        "Ожидание вопроса…".to_string()
                    } else if !trace.arguments.is_empty() && trace.arguments != "{}" {
                        trace.arguments.clone()
                    } else {
                        "Вопрос без текста.".to_string()
                    }),
            )
            .into_any_element();
    };

    let body = div()
        .text_size(TEXT_BODY)
        .line_height(relative(1.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(COLOR_TEXT_PRIMARY)
        .whitespace_normal()
        .child(q_text);

    let mut card = card.child(body);

    if !options.is_empty() {
        let options_list = v_flex()
            .w_full()
            .gap_2()
            .children(options.into_iter().enumerate().map(|(idx, opt)| {
                let opt_for_click = opt.clone();
                let state_clone = state_entity.clone();

                Button::new(format!(
                    "ask-user-opt-{idx}-{}",
                    opt.chars().take(8).collect::<String>()
                ))
                .outline()
                .w_full()
                .with_size(Size::Medium)
                .label(opt)
                .on_click(move |_, _window, cx| {
                    let msg = opt_for_click.clone();
                    state_clone.update(cx, |state, _cx| {
                        state.send_message(msg);
                    });
                })
            }));

        card = card.child(options_list);
    }

    card.into_any_element()
}
