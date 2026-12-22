//! Telegram-facing rendering of agent events.
//!
//! Keeps the transport layer dumb: `format_tool_status` produces the short
//! status line shown while tools run, `split_message` enforces Telegram's
//! 4096-character limit on final answers, and `escape_html` / `md_to_html`
//! convert the model's Markdown into Telegram's safe HTML subset.

/// Telegram's hard limit on a single message, in characters.
#[cfg_attr(not(test), allow(dead_code))]
pub const MAX_MESSAGE_LEN: usize = 4096;

/// Upper bound for the single editable status message: shorter than the real
/// limit so a Markdown->HTML expansion or a trailing status line never pushes
/// a flush past the hard cap.
pub const LIVE_FLUSH_LIMIT: usize = 3800;

/// Short human-readable status line for a tool call, e.g. `🔧 read_file src/main.rs`.
pub fn format_tool_status(name: &str, arguments: &str) -> String {
    let detail = extract_path_detail(arguments);
    match detail {
        Some(d) if !d.is_empty() => format!("🔧 {name} {d}"),
        _ => format!("🔧 {name}"),
    }
}

/// Pull the most informative path/command argument out of a JSON tool
/// argument blob. Falls back to the first string value so arbitrary tools
/// still show something useful.
fn extract_path_detail(arguments: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(arguments).ok()?;
    let obj = value.as_object()?;
    for key in ["path", "command", "query", "pattern"] {
        if let Some(s) = obj.get(key).and_then(|v| v.as_str()) {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(first_line(trimmed));
            }
        }
    }
    obj.values().find_map(|v| v.as_str()).map(first_line)
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").trim().to_string()
}

/// Split `text` into chunks of at most `limit` chars, preferring natural
/// break points (blank lines, then newlines, then spaces).
pub fn split_message(text: &str, limit: usize) -> Vec<String> {
    let limit = limit.max(1);
    if text.chars().count() <= limit {
        return vec![text.to_string()];
    }
    let mut chunks = Vec::new();
    let mut rest = text;
    while rest.chars().count() > limit {
        let take: String = rest.chars().take(limit).collect();
        let split_byte = take
            .rfind("\n\n")
            .or_else(|| take.rfind('\n'))
            .or_else(|| take.rfind(' '))
            .filter(|&idx| idx > 0)
            .unwrap_or(take.len());
        let (chunk, remainder) = rest.split_at(split_byte);
        let chunk = chunk.trim_end();
        if !chunk.is_empty() {
            chunks.push(chunk.to_string());
        }
        rest = remainder.trim_start();
        if rest.is_empty() {
            break;
        }
    }
    if !rest.trim().is_empty() {
        chunks.push(rest.trim().to_string());
    }
    if chunks.is_empty() {
        vec![String::new()]
    } else {
        chunks
    }
}

/// Escape the three characters Telegram's HTML parser treats specially.
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Convert a small, predictable subset of Markdown to Telegram HTML.
///
/// Supported: fenced code blocks (```...``` -> <pre>), inline code
/// (`...` -> <code>), bold (**x** -> <b>x</b>), italic (*x* -> <i>x</i>).
/// Everything else is escaped plain text. The result may exceed the source
/// length; callers are expected to flush under `LIVE_FLUSH_LIMIT` and let
/// `split_message` handle final, long answers.
pub fn md_to_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(fence_start) = remaining.find("```") {
        out.push_str(&inline_md_to_html(&remaining[..fence_start]));
        let after_fence = &remaining[fence_start + 3..];
        let language_end = after_fence.find('\n').unwrap_or(after_fence.len());
        let body_start = language_end.min(after_fence.len());
        let body = if body_start < after_fence.len() {
            &after_fence[body_start + 1..]
        } else {
            &after_fence[body_start..]
        };
        match body.find("```") {
            Some(end) => {
                out.push_str("<pre>");
                out.push_str(&escape_html(body[..end].trim_end_matches('\n')));
                out.push_str("</pre>");
                remaining = &body[end + 3..];
            }
            None => {
                out.push_str("<pre>");
                out.push_str(&escape_html(body.trim_end_matches('\n')));
                out.push_str("</pre>");
                remaining = "";
            }
        }
    }
    if !remaining.is_empty() {
        out.push_str(&inline_md_to_html(remaining));
    }
    out
}

fn inline_md_to_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(code_start) = remaining.find('`') {
        out.push_str(&emphasis_to_html(&remaining[..code_start]));
        let after = &remaining[code_start + 1..];
        match after.find('`') {
            Some(end) => {
                out.push_str("<code>");
                out.push_str(&escape_html(&after[..end]));
                out.push_str("</code>");
                remaining = &after[end + 1..];
            }
            None => {
                out.push('`');
                remaining = after;
            }
        }
    }
    if !remaining.is_empty() {
        out.push_str(&emphasis_to_html(remaining));
    }
    out
}

/// Bold then italic pass over already-escaped text. Bold markers are
/// consumed first so `**x**` never degrades into two italic spans.
fn emphasis_to_html(text: &str) -> String {
    let escaped = escape_html(text);
    let mut out = String::with_capacity(escaped.len());
    let mut remaining = escaped.as_str();
    while let Some(bold_start) = remaining.find("**") {
        out.push_str(&italic_to_html(&remaining[..bold_start]));
        let after = &remaining[bold_start + 2..];
        match after.find("**") {
            Some(end) if end > 0 => {
                out.push_str("<b>");
                out.push_str(&italic_to_html(&after[..end]));
                out.push_str("</b>");
                remaining = &after[end + 2..];
            }
            _ => {
                out.push_str("**");
                remaining = after;
            }
        }
    }
    if !remaining.is_empty() {
        out.push_str(&italic_to_html(remaining));
    }
    out
}

fn italic_to_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut remaining = text;
    while let Some(start) = remaining.find('*') {
        out.push_str(&remaining[..start]);
        let after = &remaining[start + 1..];
        match after.find('*') {
            Some(end) if end > 0 => {
                out.push_str("<i>");
                out.push_str(&after[..end]);
                out.push_str("</i>");
                remaining = &after[end + 1..];
            }
            _ => {
                out.push('*');
                remaining = after;
            }
        }
    }
    out.push_str(remaining);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_blank_line_before_limit() {
        let text = format!("{}\n\n{}", "a".repeat(4000), "b".repeat(200));
        let chunks = split_message(&text, MAX_MESSAGE_LEN);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0].len(), 4000);
    }

    #[test]
    fn hard_cut_when_no_breakpoint() {
        let text = "x".repeat(9000);
        let chunks = split_message(&text, MAX_MESSAGE_LEN);
        assert_eq!(chunks.len(), 3);
        assert!(chunks.iter().all(|c| c.chars().count() <= MAX_MESSAGE_LEN));
    }

    #[test]
    fn splits_cyrillic_on_newline_instead_of_hard_cut() {
        // Multi-byte UTF-8: byte offset of '\n' exceeds char limit (12)
        // when text has 2-byte Cyrillic letters.
        let text = format!("{}\n{}", "привет".repeat(1), "мир".repeat(4));
        let chunks = split_message(&text, 12);
        assert_eq!(chunks.len(), 2);
        assert_eq!(chunks[0], "привет");
        assert_eq!(chunks[1], "мирмирмирмир");
    }

    #[test]
    fn short_text_stays_single_chunk() {
        assert_eq!(split_message("hello", MAX_MESSAGE_LEN), vec!["hello"]);
    }

    #[test]
    fn escapes_html_specials() {
        assert_eq!(escape_html("a < b & c > d"), "a &lt; b &amp; c &gt; d");
    }

    #[test]
    fn converts_code_blocks_and_bold() {
        let html = md_to_html("run **this**:\n```rust\nlet x = 1 < 2;\n```");
        assert!(html.contains("<b>this</b>"));
        assert!(html.contains("<pre>let x = 1 &lt; 2;</pre>"));
    }

    #[test]
    fn tool_status_prefers_path() {
        assert_eq!(
            format_tool_status("read_file", r#"{"path": "src/main.rs"}"#),
            "🔧 read_file src/main.rs"
        );
        assert_eq!(format_tool_status("exec", r#"{"command": "cargo test"}"#), "🔧 exec cargo test");
        assert_eq!(format_tool_status("remember", "{}"), "🔧 remember");
    }
}
