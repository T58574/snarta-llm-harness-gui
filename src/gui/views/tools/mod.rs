pub mod ask_user;
pub mod fs;
pub mod plan;
pub mod search;
pub mod shell;

use crate::chat::session::ToolTrace;
use crate::gui::anim::tools::render_tool_progress_bar;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use crate::gui::theme::{
    COLOR_BG_ELEVATED, COLOR_BORDER, COLOR_TEXT_MUTED, COLOR_TEXT_PRIMARY, COLOR_TEXT_SUBTLE,
    FONT_MONO, TEXT_CODE, TEXT_META,
};
use gpui::prelude::FluentBuilder as _;
use gpui::*;
use gpui_component::spinner::Spinner;
use gpui_component::{Icon, Sizable, Size, h_flex, v_flex};
use std::borrow::Cow;

/// Collapses newlines and runs of whitespace into a single compact preview line.
pub fn single_line_preview(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    let mut count = 0usize;

    for ch in raw.trim().chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                count += 1;
                prev_ws = true;
            }
        } else {
            out.push(ch);
            count += 1;
            prev_ws = false;
        }
        if count >= max_chars {
            out.push('…');
            break;
        }
    }
    out
}

/// Shared quiet disclosure row for routine tool calls (no nested boxes, strictly clipped & non-overflowing).
#[allow(clippy::too_many_arguments)]
pub fn render_compact_tool_row(
    tool_key: String,
    icon: Icon,
    label: impl Into<Cow<'static, str>>,
    summary: String,
    meta: Option<String>,
    is_running: bool,
    has_details: bool,
    state_entity: &Entity<AppState>,
    cx: &mut App,
    details: impl FnOnce() -> AnyElement,
) -> AnyElement {
    let is_expanded = has_details && state_entity.read(cx).is_tool_expanded(&tool_key);
    let label_str: SharedString = match label.into() {
        Cow::Borrowed(s) => SharedString::from(s),
        Cow::Owned(s) => SharedString::from(s),
    };
    let toggle_key = tool_key.clone();
    let state_for_toggle = state_entity.clone();

    let header = h_flex()
        .id(SharedString::from(format!("tool-row-{tool_key}")))
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .items_center()
        .gap_2()
        .px_2()
        .py_1()
        .rounded_md()
        .when(has_details, |el| {
            el.cursor_pointer()
                .hover(|s| s.bg(COLOR_BG_ELEVATED))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    state_for_toggle.update(cx, |s, cx| {
                        s.toggle_tool_expanded(&toggle_key);
                        cx.notify();
                    });
                })
        })
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .w(px(16.0))
                .child(if is_running {
                    Spinner::new()
                        .with_size(Size::XSmall)
                        .color(COLOR_TEXT_SUBTLE)
                        .into_any_element()
                } else {
                    icon.size(px(13.0))
                        .text_color(COLOR_TEXT_MUTED)
                        .into_any_element()
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(TEXT_META)
                .font_weight(FontWeight::MEDIUM)
                .text_color(COLOR_TEXT_SUBTLE)
                .child(label_str),
        )
        .children((!summary.is_empty()).then(|| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .truncate()
                .font_family(FONT_MONO)
                .text_size(TEXT_META)
                .text_color(COLOR_TEXT_MUTED)
                .child(summary)
        }))
        .children(meta.filter(|m| !m.is_empty()).map(|m| {
            div()
                .flex_shrink_0()
                .text_size(TEXT_META)
                .text_color(COLOR_TEXT_MUTED)
                .child(m)
        }))
        .children(is_running.then(|| {
            div()
                .flex_shrink_0()
                .text_size(TEXT_META)
                .text_color(COLOR_TEXT_PRIMARY)
                .child("Выполняется…")
        }))
        .children(has_details.then(|| {
            div().flex_shrink_0().child(
                if is_expanded {
                    icons::chevron_down()
                } else {
                    icons::chevron_right()
                }
                .size(px(12.0))
                .text_color(COLOR_TEXT_MUTED),
            )
        }));

    v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .gap_1()
        .child(header)
        .children(is_expanded.then(|| {
            v_flex()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .ml_3()
                .pl_3p5()
                .py_1p5()
                .border_l_2()
                .border_color(COLOR_BORDER)
                .gap_2()
                .child(details())
        }))
        .into_any_element()
}

/// Renders an indented, wrapped, scrollable monochrome output block inside expanded tool details.
pub fn render_tool_output_block(id: String, text: String) -> AnyElement {
    div()
        .id(SharedString::from(id))
        .w_full()
        .min_w_0()
        .max_h(px(260.0))
        .overflow_y_scroll()
        .overflow_x_hidden()
        .font_family(FONT_MONO)
        .text_size(TEXT_CODE)
        .line_height(relative(1.45))
        .text_color(COLOR_TEXT_MUTED)
        .whitespace_normal()
        .child(text)
        .into_any_element()
}

/// Main dispatcher that renders a specialized representation for any agent harness tool.
pub fn render_tool_trace(
    tool_key: &str,
    trace: &ToolTrace,
    is_streaming: bool,
    state_entity: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    match trace.name.as_str() {
        "ask_user" => ask_user::render_ask_user(trace, is_streaming, state_entity, window, cx),
        "plan_mode" => plan::render_plan_mode(trace, is_streaming),
        "task_create" | "task_update" | "task_list" => {
            plan::render_task_card(tool_key, trace, is_streaming, state_entity, cx)
        }
        "read_file" | "write_file" | "edit_file" | "delete_file" | "remember" | "write_note" => {
            fs::render_fs_card(tool_key, trace, is_streaming, state_entity, cx)
        }
        "exec" | "shell_start" | "shell_output" | "shell_kill" => {
            shell::render_shell_card(tool_key, trace, is_streaming, state_entity, cx)
        }
        "web_search"
        | "firecrawl_scrape"
        | "firecrawl_search"
        | "firecrawl_map"
        | "firecrawl_crawl"
        | "alexandria_search"
        | "alexandria_scrape"
        | "glob_files"
        | "grep_files"
        | "list_files"
        | "change_dir"
        | "cd"
        | "view_image" => search::render_search_card(tool_key, trace, is_streaming, state_entity, cx),
        other => {
            let summary = single_line_preview(&trace.arguments, 100);
            let output = trace.output.clone();
            let has_details = !output.trim().is_empty() || trace.arguments.len() > 80;
            let args_full = trace.arguments.clone();
            let key = tool_key.to_string();
            render_compact_tool_row(
                key.clone(),
                icons::terminal(),
                other.to_string(),
                summary,
                None,
                is_streaming,
                has_details,
                state_entity,
                cx,
                move || {
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap_1p5()
                        .children((!args_full.trim().is_empty()).then(|| {
                            render_tool_output_block(format!("raw-args-{key}"), args_full)
                        }))
                        .children((!output.trim().is_empty()).then(|| {
                            render_tool_output_block(format!("raw-out-{key}"), output)
                        }))
                        .into_any_element()
                },
            )
        }
    }
}

/// Renders a quiet vertical sequence of tool traces for a turn or streaming step.
pub fn render_tool_traces(
    step_key: &str,
    tools: &[ToolTrace],
    is_streaming: bool,
    state_entity: &Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if tools.is_empty() {
        return div().into_any_element();
    }

    v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .gap_1()
        .children(tools.iter().enumerate().map(|(idx, t)| {
            let tool_key = format!("{step_key}-tool-{idx}");
            let is_running =
                is_streaming && (t.output == "Running..." || t.output == "Выполняется...");
            let card = render_tool_trace(&tool_key, t, is_running, state_entity, window, cx);
            if is_running {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap_1()
                    .child(card)
                    .child(render_tool_progress_bar(format!("tool-pb-{tool_key}"), true))
                    .into_any_element()
            } else {
                card
            }
        }))
        .into_any_element()
}
