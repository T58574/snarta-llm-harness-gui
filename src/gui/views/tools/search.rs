use super::{render_compact_tool_row, render_tool_output_block};
use crate::chat::session::ToolTrace;
use crate::gui::icons::icons;
use crate::gui::state::AppState;
use gpui::*;
use serde_json::Value;

/// Renders a quiet monochrome disclosure row for search, web, and discovery tools.
pub fn render_search_card(
    tool_key: &str,
    trace: &ToolTrace,
    is_streaming: bool,
    state_entity: &Entity<AppState>,
    cx: &mut App,
) -> AnyElement {
    let args: Value = serde_json::from_str(&trace.arguments).unwrap_or(Value::Null);
    let output = trace.output.clone();
    let has_details = !output.trim().is_empty();
    let key = tool_key.to_string();

    let (icon, label, summary, meta) = match trace.name.as_str() {
        "web_search" => {
            let query = args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let provider = args
                .get("provider")
                .and_then(|v| v.as_str())
                .filter(|p| *p != "cascade")
                .map(ToString::to_string);
            (icons::globe(), "Поиск", query, provider)
        }
        "firecrawl_scrape" | "firecrawl_search" | "firecrawl_map" | "firecrawl_crawl" => {
            let lbl = match trace.name.as_str() {
                "firecrawl_scrape" => "Страница",
                "firecrawl_search" => "Поиск",
                "firecrawl_map" => "Карта сайта",
                _ => "Обход сайта",
            };
            let title = args
                .get("url")
                .or_else(|| args.get("query"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            (icons::globe(), lbl, title, None)
        }
        "alexandria_search" | "alexandria_scrape" => {
            let is_scrape = trace.name == "alexandria_scrape";
            let lbl = if is_scrape {
                "Сбор данных"
            } else {
                "Каталог"
            };
            let title = if is_scrape {
                let p = args.get("provider").and_then(|v| v.as_str()).unwrap_or("");
                let c = args
                    .get("capability")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                format!("{p} / {c}")
            } else {
                args.get("query")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string()
            };
            (icons::globe(), lbl, title, None)
        }
        "glob_files" => {
            let pattern = args.get("pattern").and_then(|v| v.as_str()).unwrap_or("*");
            let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            (
                icons::search(),
                "Поиск файлов",
                format!("{pattern} ({path})"),
                None,
            )
        }
        "grep_files" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
            (
                icons::search(),
                "Поиск текста",
                format!("{query} ({path})"),
                None,
            )
        }
        "list_files" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or(".")
                .to_string();
            (icons::folder(), "Папка", path, None)
        }
        "change_dir" | "cd" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            (icons::folder_open(), "Рабочая папка", path, None)
        }
        "view_image" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            (icons::image(), "Изображение", path, None)
        }
        _ => return div().into_any_element(),
    };

    render_compact_tool_row(
        key.clone(),
        icon,
        label,
        summary,
        meta,
        is_streaming,
        has_details,
        state_entity,
        cx,
        move || render_tool_output_block(format!("search-out-{key}"), output),
    )
}
