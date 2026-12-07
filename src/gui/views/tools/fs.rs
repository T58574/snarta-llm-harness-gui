use super::{render_compact_tool_row, render_tool_output_block, single_line_preview};
use crate::chat::session::ToolTrace;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{
    COLOR_ACCENT_GREEN, COLOR_ACCENT_GREEN_MUTED, COLOR_DANGER, COLOR_DANGER_MUTED,
    COLOR_TEXT_SUBTLE, FONT_MONO, TEXT_CODE, TEXT_UI,
};
use gpui::*;
use gpui_component::v_flex;
use serde_json::Value;

/// Renders a quiet monochrome disclosure row for filesystem & memory tools.
pub fn render_fs_card(
    tool_key: &str,
    trace: &ToolTrace,
    is_streaming: bool,
    state_entity: &Entity<AppState>,
    cx: &mut App,
) -> AnyElement {
    let args: Value = serde_json::from_str(&trace.arguments).unwrap_or(Value::Null);
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let key = tool_key.to_string();

    match trace.name.as_str() {
        "read_file" => {
            let start = args.get("start_line").and_then(|v| v.as_u64());
            let end = args.get("end_line").and_then(|v| v.as_u64());
            let range_label = match (start, end) {
                (Some(s), Some(e)) => Some(format!("{s}..{e}")),
                (Some(s), None) => Some(format!("с {s}")),
                _ => None,
            };
            let output = trace.output.clone();
            let has_details = !output.trim().is_empty();

            render_compact_tool_row(
                key.clone(),
                icons::file_text(),
                "Чтение",
                path,
                range_label,
                is_streaming,
                has_details,
                state_entity,
                cx,
                move || render_tool_output_block(format!("read-out-{key}"), output),
            )
        }
        "write_file" => {
            let append = args.get("append").and_then(|v| v.as_bool()).unwrap_or(false);
            let content_len = args
                .get("content")
                .and_then(|v| v.as_str())
                .map_or(0, str::len);
            let output = trace.output.clone();
            let has_details = !output.trim().is_empty();

            render_compact_tool_row(
                key.clone(),
                icons::file_pen(),
                if append { "Дозапись" } else { "Запись" },
                path,
                Some(format!("{content_len} Б")),
                is_streaming,
                has_details,
                state_entity,
                cx,
                move || render_tool_output_block(format!("write-out-{key}"), output),
            )
        }
        "edit_file" => {
            let mut pairs: Vec<(String, String)> = Vec::new();
            if let Some(arr) = args.get("edits").and_then(|v| v.as_array()) {
                for item in arr {
                    let old_t = item
                        .get("old_text")
                        .or_else(|| item.get("old_string"))
                        .or_else(|| item.get("target"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let new_t = item
                        .get("new_text")
                        .or_else(|| item.get("new_string"))
                        .or_else(|| item.get("replacement"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    pairs.push((old_t, new_t));
                }
            }
            if pairs.is_empty() {
                let old_text = args
                    .get("old_text")
                    .or_else(|| args.get("old_string"))
                    .or_else(|| args.get("target"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let new_text = args
                    .get("new_text")
                    .or_else(|| args.get("new_string"))
                    .or_else(|| args.get("replacement"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                if !old_text.is_empty() || !new_text.is_empty() {
                    pairs.push((old_text, new_text));
                }
            }
            let has_details = !pairs.is_empty();

            render_compact_tool_row(
                key,
                icons::file_pen(),
                "Правка",
                path,
                None,
                is_streaming,
                has_details,
                state_entity,
                cx,
                move || {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .gap_1p5()
                        .children(pairs.into_iter().map(|(old_text, new_text)| {
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap_1()
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(COLOR_DANGER_MUTED)
                                        .font_family(FONT_MONO)
                                        .text_size(TEXT_CODE)
                                        .text_color(COLOR_DANGER)
                                        .whitespace_normal()
                                        .child(format!("- {old_text}")),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .px_2()
                                        .py_1()
                                        .rounded_sm()
                                        .bg(COLOR_ACCENT_GREEN_MUTED)
                                        .font_family(FONT_MONO)
                                        .text_size(TEXT_CODE)
                                        .text_color(COLOR_ACCENT_GREEN)
                                        .whitespace_normal()
                                        .child(format!("+ {new_text}")),
                                )
                        }))
                        .into_any_element()
                },
            )
        }
        "delete_file" => {
            let output = trace.output.clone();
            let has_details = !output.trim().is_empty();

            render_compact_tool_row(
                key.clone(),
                icons::trash(),
                "Удаление",
                path,
                None,
                is_streaming,
                has_details,
                state_entity,
                cx,
                move || render_tool_output_block(format!("del-out-{key}"), output),
            )
        }
        "remember" => {
            let text = args
                .get("text")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let preview = single_line_preview(&text, 90);
            let has_details = !text.is_empty();

            render_compact_tool_row(
                key,
                icons::brain(),
                "Память",
                preview,
                None,
                is_streaming,
                has_details,
                state_entity,
                cx,
                move || {
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(TEXT_UI)
                        .line_height(relative(1.5))
                        .text_color(COLOR_TEXT_SUBTLE)
                        .whitespace_normal()
                        .child(text)
                        .into_any_element()
                },
            )
        }
        "write_note" => {
            let content = args
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let has_details = !content.is_empty();

            render_compact_tool_row(
                key.clone(),
                icons::file_text(),
                "Заметка",
                path,
                None,
                is_streaming,
                has_details,
                state_entity,
                cx,
                move || render_tool_output_block(format!("note-out-{key}"), content),
            )
        }
        _ => div().into_any_element(),
    }
}
