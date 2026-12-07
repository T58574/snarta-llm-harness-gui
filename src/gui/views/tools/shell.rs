use super::{render_compact_tool_row, render_tool_output_block, single_line_preview};
use crate::chat::session::ToolTrace;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{COLOR_TEXT_SUBTLE, FONT_MONO, TEXT_CODE};
use gpui::*;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::{Sizable, Size, h_flex, v_flex};
use serde_json::Value;

/// Renders a compact, non-overflowing disclosure row for shell tools (`exec`, `shell_start`, `shell_output`, `shell_kill`).
pub fn render_shell_card(
    tool_key: &str,
    trace: &ToolTrace,
    is_streaming: bool,
    state_entity: &Entity<AppState>,
    cx: &mut App,
) -> AnyElement {
    let args: Value = serde_json::from_str(&trace.arguments).unwrap_or(Value::Null);

    let cmd = args
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let job_id = args
        .get("job_id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    let (label, summary) = match trace.name.as_str() {
        "exec" => ("Терминал", single_line_preview(&cmd, 110)),
        "shell_start" => ("Фоновая команда", single_line_preview(&cmd, 110)),
        "shell_output" => ("Вывод фона", format!("задача {job_id}")),
        "shell_kill" => ("Остановка", format!("задача {job_id}")),
        _ => ("Шелл", single_line_preview(&cmd, 110)),
    };

    let output = trace.output.trim().to_string();
    let has_meaningful_output =
        !output.is_empty() && output != "(completed with no output)";
    let is_multiline_or_long = cmd.contains('\n') || cmd.chars().count() > 72;
    let has_details = has_meaningful_output || is_multiline_or_long || !cmd.is_empty();
    let key = tool_key.to_string();

    render_compact_tool_row(
        key.clone(),
        icons::terminal(),
        label,
        summary,
        None,
        is_streaming,
        has_details,
        state_entity,
        cx,
        move || {
            let copy_cmd = cmd.clone();
            v_flex()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .gap_2()
                .children((!cmd.is_empty()).then(|| {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_start()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .font_family(FONT_MONO)
                                .text_size(TEXT_CODE)
                                .line_height(relative(1.45))
                                .text_color(COLOR_TEXT_SUBTLE)
                                .whitespace_normal()
                                .child(cmd),
                        )
                        .child(
                            div().flex_shrink_0().child(
                                Button::new(SharedString::from(format!("copy-cmd-{key}")))
                                    .ghost()
                                    .with_size(Size::XSmall)
                                    .icon(icons::copy())
                                    .on_click(move |_, _window, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_cmd.clone(),
                                        ));
                                    }),
                            ),
                        )
                }))
                .children(has_meaningful_output.then(|| {
                    render_tool_output_block(format!("shell-out-{key}"), output)
                }))
                .into_any_element()
        },
    )
}
