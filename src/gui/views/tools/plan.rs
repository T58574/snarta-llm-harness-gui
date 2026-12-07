use super::render_compact_tool_row;
use crate::chat::session::ToolTrace;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{
    COLOR_ACCENT_GREEN, COLOR_BG_ELEVATED, COLOR_BORDER, COLOR_DANGER, COLOR_TEXT_MUTED,
    COLOR_TEXT_PRIMARY, COLOR_TEXT_SUBTLE, TEXT_META, TEXT_UI,
};
use gpui::*;
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

/// Renders a context-shift block for `plan_mode` (one of the rare cases that genuinely changes process context).
pub fn render_plan_mode(trace: &ToolTrace, _is_streaming: bool) -> AnyElement {
    let args: Value = serde_json::from_str(&trace.arguments).unwrap_or(Value::Null);
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let summary = args
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let is_enter = action == "enter";

    v_flex()
        .w_full()
        .min_w_0()
        .px_4()
        .py_3()
        .my_1()
        .rounded_xl()
        .bg(COLOR_BG_ELEVATED)
        .border_1()
        .border_color(COLOR_BORDER)
        .gap_1p5()
        .child(
            div()
                .text_size(TEXT_META)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if is_enter {
                    COLOR_TEXT_PRIMARY
                } else {
                    COLOR_ACCENT_GREEN
                })
                .child(if is_enter {
                    "Режим планирования"
                } else {
                    "План утверждён"
                }),
        )
        .child(
            div()
                .text_size(TEXT_UI)
                .line_height(relative(1.5))
                .text_color(COLOR_TEXT_SUBTLE)
                .whitespace_normal()
                .child(if is_enter {
                    "Изменения файлов и команды терминала приостановлены до утверждения плана."
                        .to_string()
                } else if !summary.is_empty() {
                    summary
                } else {
                    "Переход к выполнению.".to_string()
                }),
        )
        .into_any_element()
}

/// Renders quiet monochrome task updates for `task_create`, `task_update`, or `task_list`.
pub fn render_task_card(
    tool_key: &str,
    trace: &ToolTrace,
    is_streaming: bool,
    state_entity: &Entity<AppState>,
    cx: &mut App,
) -> AnyElement {
    let args: Value = serde_json::from_str(&trace.arguments).unwrap_or(Value::Null);
    let key = tool_key.to_string();

    match trace.name.as_str() {
        "task_create" => {
            let subject = args
                .get("subject")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let desc = args
                .get("description")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let has_details = !desc.is_empty();

            render_compact_tool_row(
                key,
                icons::list_checks(),
                "Задача",
                subject,
                Some("ожидает".to_string()),
                is_streaming,
                has_details,
                state_entity,
                cx,
                move || {
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(TEXT_UI)
                        .text_color(COLOR_TEXT_MUTED)
                        .whitespace_normal()
                        .child(desc)
                        .into_any_element()
                },
            )
        }
        "task_update" => {
            let id = args.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
            let status = args
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();

            let status_label = match status.as_str() {
                "completed" | "done" => "выполнена",
                "in_progress" | "progress" => "в работе",
                "blocked" => "заблокирована",
                "pending" => "ожидает",
                other => other,
            };

            render_compact_tool_row(
                key,
                icons::list_checks(),
                format!("Задача #{id}"),
                status_label.to_string(),
                None,
                is_streaming,
                false,
                state_entity,
                cx,
                || div().into_any_element(),
            )
        }
        "task_list" => {
            let lines: Vec<String> = trace
                .output
                .lines()
                .filter(|l| !l.starts_with("###") && !l.trim().is_empty())
                .map(ToString::to_string)
                .collect();
            let count = lines.len();

            render_compact_tool_row(
                key,
                icons::list_checks(),
                "Список задач",
                format!("{count}"),
                None,
                is_streaming,
                !lines.is_empty(),
                state_entity,
                cx,
                move || {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1()
                        .children(lines.into_iter().map(|line_str| {
                            let (badge_icon, color) = if line_str.starts_with("[x]") {
                                (icons::check().size(px(12.0)), COLOR_ACCENT_GREEN)
                            } else if line_str.starts_with("[>]") {
                                (icons::play().size(px(12.0)), COLOR_TEXT_PRIMARY)
                            } else if line_str.starts_with("[!]") {
                                (icons::close().size(px(12.0)), COLOR_DANGER)
                            } else {
                                (icons::chevron_right().size(px(12.0)), COLOR_TEXT_MUTED)
                            };

                            let clean_label = line_str
                                .trim_start_matches(['[', ']', 'x', '>', '!', ' '])
                                .trim()
                                .to_string();

                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap_2()
                                .text_size(TEXT_UI)
                                .child(badge_icon.text_color(color))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(COLOR_TEXT_SUBTLE)
                                        .whitespace_normal()
                                        .child(clean_label),
                                )
                        }))
                        .into_any_element()
                },
            )
        }
        _ => div().into_any_element(),
    }
}
