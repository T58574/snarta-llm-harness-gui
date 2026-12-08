use crate::tools::security::{is_protected_path, resolve_inside_life, resolve_user_path};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

impl FileFingerprint {
    fn from_path(path: &Path) -> Option<Self> {
        let meta = fs::metadata(path).ok()?;
        Some(Self {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// Ledger for tracking files read during the current agent session along with
/// their last-observed size/mtime to detect external modifications before editing.
pub struct ReadLedger {
    read_paths: Mutex<HashMap<PathBuf, Option<FileFingerprint>>>,
}

impl Default for ReadLedger {
    fn default() -> Self {
        Self {
            read_paths: Mutex::new(HashMap::new()),
        }
    }
}

impl ReadLedger {
    pub fn global() -> &'static ReadLedger {
        static LEDGER: OnceLock<ReadLedger> = OnceLock::new();
        LEDGER.get_or_init(ReadLedger::default)
    }

    pub fn record_read(&self, path: &Path) {
        let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let fp = FileFingerprint::from_path(&canon);
        if let Ok(mut map) = self.read_paths.lock() {
            map.insert(canon, fp);
        }
    }

    pub fn has_read(&self, path: &Path) -> bool {
        let cand = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Ok(map) = self.read_paths.lock() {
            map.contains_key(&cand)
        } else {
            false
        }
    }

    /// Returns true if the file was previously read and has since changed on disk.
    pub fn is_stale(&self, path: &Path) -> bool {
        let cand = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let recorded = self
            .read_paths
            .lock()
            .ok()
            .and_then(|map| map.get(&cand).copied().flatten());
        match (recorded, FileFingerprint::from_path(&cand)) {
            (Some(old_fp), Some(cur_fp)) => old_fp != cur_fp,
            _ => false,
        }
    }
}

/// Options for reading files with pagination and offset support.
#[derive(Debug, Clone, Default)]
pub struct ReadFileOptions {
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    pub byte_offset: Option<usize>,
    pub limit: Option<usize>,
}

pub fn harness_read_file(
    cwd: &Path,
    life_dir: &Path,
    rel_path: &str,
    opts: ReadFileOptions,
    max_bytes: u64,
) -> io::Result<String> {
    let target = resolve_user_path(cwd, life_dir, rel_path)?;
    if !target.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("FILE_NOT_FOUND: file '{}' does not exist", target.display()),
        ));
    }
    if target.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "IS_DIRECTORY: '{}' is a directory, not a file",
                target.display()
            ),
        ));
    }

    let meta = fs::metadata(&target)?;
    let total_len = meta.len();
    let hard_read_cap = max_bytes.saturating_mul(8).max(8 * 1024 * 1024);
    if total_len > hard_read_cap && opts.byte_offset.is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "FILE_TOO_LARGE: file is {total_len} bytes (pagination cap: {hard_read_cap} bytes). Use byte_offset pagination."
            ),
        ));
    }

    let raw = if let Some(offset) = opts.byte_offset {
        use std::io::{Read, Seek, SeekFrom};
        if (offset as u64) >= total_len {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("OUT_OF_BOUNDS: byte_offset {offset} exceeds file size {total_len}"),
            ));
        }
        let mut f = fs::File::open(&target)?;
        f.seek(SeekFrom::Start(offset as u64))?;
        let mut buf = Vec::new();
        f.take(max_bytes).read_to_end(&mut buf)?;
        String::from_utf8_lossy(&buf).into_owned()
    } else {
        fs::read_to_string(&target).map_err(|e| {
            if e.kind() == io::ErrorKind::InvalidData {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "BINARY_FILE: '{}' is not valid UTF-8 text ({total_len} bytes). Use exec or byte_offset to inspect binary files.",
                        target.display()
                    ),
                )
            } else {
                e
            }
        })?
    };
    ReadLedger::global().record_read(&target);

    let slice = &raw[..];

    let all_lines: Vec<&str> = slice.lines().collect();
    let total_lines = all_lines.len();

    let start = opts.start_line.unwrap_or(1).max(1);
    let end = opts.end_line.unwrap_or(total_lines).min(total_lines);

    if start > total_lines && total_lines > 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("OUT_OF_BOUNDS: start_line {start} exceeds total lines {total_lines}"),
        ));
    }

    let limit = opts.limit.unwrap_or(usize::MAX);
    let mut out = String::new();
    let mut count = 0;

    let line_offset = if opts.byte_offset.is_some() {
        0
    } else {
        start.saturating_sub(1)
    };
    let slice_lines = if total_lines == 0 {
        &[]
    } else {
        let actual_end = if let Some(lim) = opts.limit {
            end.min(start.saturating_add(lim.saturating_sub(1)))
        } else {
            end
        };
        let s_idx = start.saturating_sub(1);
        let e_idx = actual_end.min(total_lines);
        if s_idx < e_idx {
            &all_lines[s_idx..e_idx]
        } else {
            &[]
        }
    };

    let width = format!("{}", line_offset + slice_lines.len()).len().max(3);

    let max_out_bytes = (max_bytes as usize).max(1024);
    let mut last_line_shown = line_offset;
    let mut capped_by_bytes = false;
    for (idx, line) in slice_lines.iter().enumerate() {
        let line_num = line_offset + idx + 1;
        let formatted = format!("{line_num:>width$} | {line}\n");
        if out.len() + formatted.len() > max_out_bytes && !out.is_empty() {
            capped_by_bytes = true;
            break;
        }
        out.push_str(&formatted);
        last_line_shown = line_num;
        count += 1;
        if count >= limit {
            break;
        }
    }

    if capped_by_bytes && opts.byte_offset.is_none() {
        let next_start = last_line_shown + 1;
        let next_end = (last_line_shown + 200).min(total_lines);
        out.push_str(&format!(
            "... [showing lines {start}-{last_line_shown} of {total_lines} ({total_len} bytes). Use start_line={next_start}, end_line={next_end} or grep_files to inspect further.]\n"
        ));
    } else if capped_by_bytes {
        out.push_str(&format!(
            "... [output capped at {max_out_bytes} bytes; use byte_offset to read further]\n"
        ));
    }

    if out.is_empty() && total_lines == 0 {
        return Ok("(file is empty)".to_string());
    }

    Ok(out.trim_end().to_string())
}

pub fn harness_write_file(
    cwd: &Path,
    life_dir: &Path,
    rel_path: &str,
    content: &str,
    append: bool,
) -> io::Result<String> {
    let clean = rel_path.trim();
    if clean.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is required",
        ));
    }
    let target = resolve_user_path(cwd, life_dir, clean)?;
    if is_protected_path(&target) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "PERMISSION_DENIED: writing to protected path '{}' is forbidden",
                target.display()
            ),
        ));
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }

    if append {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&target)?
            .write_all(content.as_bytes())?;
    } else {
        fs::write(&target, content)?;
    }

    ReadLedger::global().record_read(&target);
    Ok(format!(
        "File saved: {} ({} bytes)",
        target.display(),
        content.len()
    ))
}

pub fn harness_edit_file(
    cwd: &Path,
    life_dir: &Path,
    rel_path: &str,
    old_text: &str,
    new_text: &str,
) -> io::Result<String> {
    let clean = rel_path.trim();
    if clean.is_empty() || old_text.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path and old_text parameters are required",
        ));
    }
    let target = resolve_user_path(cwd, life_dir, clean)?;
    if is_protected_path(&target) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "PERMISSION_DENIED: editing protected path '{}' is forbidden",
                target.display()
            ),
        ));
    }
    if !target.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("FILE_NOT_FOUND: file '{}' does not exist", target.display()),
        ));
    }

    // Ledger & freshness check
    let has_read = ReadLedger::global().has_read(&target);
    let is_stale = ReadLedger::global().is_stale(&target);
    let ledger_notice = if !has_read {
        " [Warning: file was edited without prior read in this session]"
    } else if is_stale {
        " [Warning: file changed on disk since last read_file]"
    } else {
        ""
    };
    let file_content = fs::read_to_string(&target)?;

    // 1. Check exact occurrences
    let occurrences = file_content.match_indices(old_text).count();
    if occurrences == 0 {
        // Tolerant match 1: line endings mismatch (CRLF vs LF)
        let norm_crlf_file = file_content.replace("\r\n", "\n");
        let norm_crlf_old = old_text.replace("\r\n", "\n");
        let crlf_matches: Vec<_> = norm_crlf_file.match_indices(&norm_crlf_old).collect();
        if crlf_matches.len() == 1 {
            let norm_crlf_new = new_text.replace("\r\n", "\n");
            let mut updated = norm_crlf_file.replacen(&norm_crlf_old, &norm_crlf_new, 1);
            if file_content.contains("\r\n") {
                updated = updated.replace('\n', "\r\n");
            }
            let diff = format_compact_diff(&file_content, &updated);
            fs::write(&target, updated)?;
            ReadLedger::global().record_read(&target);
            return Ok(format!(
                "File edited successfully (normalized line endings): {}{ledger_notice}{diff}",
                target.display()
            ));
        }

        // Tolerant match 2: whitespace/indentation tolerant line sequence match (preserving blank lines)
        let file_lines: Vec<&str> = file_content.lines().collect();
        let old_lines_raw: Vec<&str> = old_text.lines().map(str::trim).collect();
        // Trim leading/trailing empty lines from old_text so minor boundary newlines don't break match
        let trim_start = old_lines_raw
            .iter()
            .position(|l| !l.is_empty())
            .unwrap_or(0);
        let trim_end = old_lines_raw
            .iter()
            .rposition(|l| !l.is_empty())
            .map(|p| p + 1)
            .unwrap_or(0);
        let old_lines = &old_lines_raw[trim_start..trim_end];

        if !old_lines.is_empty() {
            let mut match_ranges: Vec<(usize, usize)> = Vec::new();
            // Pass A: line-by-line trimmed match (including internal blank lines)
            for i in 0..=file_lines.len().saturating_sub(old_lines.len()) {
                if old_lines
                    .iter()
                    .enumerate()
                    .all(|(j, old_l)| file_lines[i + j].trim() == *old_l)
                {
                    match_ranges.push((i, i + old_lines.len()));
                }
            }

            // Pass B: if blank-line count differed, match non-empty lines while skipping blank lines in both
            if match_ranges.is_empty() {
                let non_empty_old: Vec<&str> = old_lines
                    .iter()
                    .copied()
                    .filter(|l| !l.is_empty())
                    .collect();
                if !non_empty_old.is_empty() {
                    let non_empty_file: Vec<(usize, &str)> = file_lines
                        .iter()
                        .enumerate()
                        .map(|(idx, l)| (idx, l.trim()))
                        .filter(|(_, l)| !l.is_empty())
                        .collect();
                    for i in 0..=non_empty_file.len().saturating_sub(non_empty_old.len()) {
                        if non_empty_old
                            .iter()
                            .enumerate()
                            .all(|(j, old_l)| non_empty_file[i + j].1 == *old_l)
                        {
                            let start_line = non_empty_file[i].0;
                            let end_line = non_empty_file[i + non_empty_old.len() - 1].0 + 1;
                            match_ranges.push((start_line, end_line));
                        }
                    }
                }
            }

            if match_ranges.len() == 1 {
                let (start_line, end_line) = match_ranges[0];
                let le = if file_content.contains("\r\n") {
                    "\r\n"
                } else {
                    "\n"
                };
                let mut new_lines = Vec::new();
                new_lines.extend_from_slice(&file_lines[..start_line]);
                new_lines.push(new_text.trim_end_matches(['\r', '\n']));
                new_lines.extend_from_slice(&file_lines[end_line..]);
                let mut updated = new_lines.join(le);
                if file_content.ends_with(le) {
                    updated.push_str(le);
                }
                let diff = format_compact_diff(&file_content, &updated);
                fs::write(&target, updated)?;
                ReadLedger::global().record_read(&target);
                return Ok(format!(
                    "File edited successfully (normalized indentation lines {}-{}): {}{ledger_notice}{diff}",
                    start_line + 1,
                    end_line,
                    target.display()
                ));
            } else if match_ranges.len() > 1 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "OLD_STRING_NOT_UNIQUE: found {} line-trimmed occurrences in {}. Please provide more surrounding lines.",
                        match_ranges.len(),
                        target.display()
                    ),
                ));
            }
        }

        // Attempt fuzzy diagnosis with numbered context snippet so the model can fix old_text
        // without spending an extra read_file step.
        let norm_file = normalize_whitespace(&file_content);
        let norm_old = normalize_whitespace(old_text);
        let mut fuzzy_hint = String::new();
        if norm_file.contains(&norm_old) {
            fuzzy_hint.push_str(
                "\nHint: match found with whitespace/newline normalization. Check exact indentation and line endings.",
            );
        }
        if let Some(snippet) = find_best_context_snippet(&file_content, old_text) {
            fuzzy_hint.push_str(&format!("\nClosest lines in file:\n{snippet}"));
        }

        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "NOT_FOUND: old_text not found in {}.{}",
                target.display(),
                fuzzy_hint
            ),
        ));
    }

    if occurrences > 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "OLD_STRING_NOT_UNIQUE: found {occurrences} occurrences of old_text in {}. Please provide more surrounding lines for a unique match.",
                target.display()
            ),
        ));
    }

    // Single exact match -> replace
    let updated = file_content.replacen(old_text, new_text, 1);
    let diff = format_compact_diff(&file_content, &updated);
    fs::write(&target, updated)?;
    ReadLedger::global().record_read(&target);

    Ok(format!(
        "File edited successfully: {}{ledger_notice}{diff}",
        target.display()
    ))
}

pub fn harness_delete_file(cwd: &Path, life_dir: &Path, rel_path: &str) -> io::Result<String> {
    let clean = rel_path.trim();
    if clean.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "path is required",
        ));
    }
    let target = resolve_user_path(cwd, life_dir, clean)?;
    if is_protected_path(&target) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "PERMISSION_DENIED: deletion in protected system directory is forbidden",
        ));
    }
    if !target.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("FILE_NOT_FOUND: file '{}' not found", clean),
        ));
    }
    if target.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "delete_file only removes files, not directories",
        ));
    }
    fs::remove_file(&target)?;
    Ok(format!("File deleted: {}", target.display()))
}

pub fn remember_fact(life_dir: &Path, text: &str) -> io::Result<String> {
    let raw = text.trim();
    if raw.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "text is required",
        ));
    }
    let one_line = raw.lines().map(str::trim).collect::<Vec<_>>().join(" ");
    let entry = format!("- [{}] {one_line}", crate::log::date_stamp_utc());
    let mem_path = resolve_inside_life(life_dir, "memory.md")?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(&mem_path)?
        .write_all(format!("{entry}\n").as_bytes())?;
    Ok(entry)
}

pub fn write_note_doc(
    life_dir: &Path,
    rel_path: &str,
    content: &str,
    append: bool,
) -> io::Result<String> {
    let rel = rel_path.trim();
    let sub = rel.strip_prefix("notes/").unwrap_or(rel);
    let target = resolve_inside_life(life_dir, &format!("notes/{sub}"))?;
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let (cp, cl) = (
        fs::canonicalize(target.parent().unwrap())?,
        fs::canonicalize(life_dir)?,
    );
    if !cp.starts_with(&cl) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "symlink escape from life/",
        ));
    }
    if append {
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&target)?
            .write_all(format!("{content}\n").as_bytes())?;
    } else {
        fs::write(&target, content)?;
    }
    Ok(format!("Note saved: notes/{sub}"))
}

fn normalize_whitespace(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Builds a compact unified-style diff of the changed region with 2 lines of surrounding context
/// (capped at 32 diff lines to stay token-efficient for local models).
pub fn format_compact_diff(before: &str, after: &str) -> String {
    let old_lines: Vec<&str> = before.lines().collect();
    let new_lines: Vec<&str> = after.lines().collect();

    let mut prefix = 0usize;
    let min_len = old_lines.len().min(new_lines.len());
    while prefix < min_len && old_lines[prefix] == new_lines[prefix] {
        prefix += 1;
    }

    let mut suffix = 0usize;
    while suffix < (old_lines.len() - prefix)
        && suffix < (new_lines.len() - prefix)
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let old_end = old_lines.len() - suffix;
    let new_end = new_lines.len() - suffix;
    if prefix == old_end && prefix == new_end {
        return String::new();
    }

    let ctx_before_start = prefix.saturating_sub(2);
    let ctx_after_end_new = (new_end + 2).min(new_lines.len());

    let mut diff_lines = Vec::new();
    diff_lines.push(format!(
        "@@ -{},{} +{},{} @@",
        ctx_before_start + 1,
        old_end.saturating_sub(ctx_before_start) + (ctx_after_end_new - new_end),
        ctx_before_start + 1,
        ctx_after_end_new.saturating_sub(ctx_before_start)
    ));
    for line in &old_lines[ctx_before_start..prefix] {
        diff_lines.push(format!(" {line}"));
    }
    for line in &old_lines[prefix..old_end] {
        diff_lines.push(format!("-{line}"));
    }
    for line in &new_lines[prefix..new_end] {
        diff_lines.push(format!("+{line}"));
    }
    for line in &new_lines[new_end..ctx_after_end_new] {
        diff_lines.push(format!(" {line}"));
    }

    const MAX_DIFF_LINES: usize = 32;
    if diff_lines.len() > MAX_DIFF_LINES {
        let omitted = diff_lines.len() - MAX_DIFF_LINES;
        diff_lines.truncate(MAX_DIFF_LINES);
        diff_lines.push(format!("... ({omitted} more diff lines omitted)"));
    }

    format!("\n```diff\n{}\n```", diff_lines.join("\n"))
}

/// Finds the best matching window in `content` for `target` and formats a numbered
/// snippet around it so the model can immediately see exact indentation and wording.
pub fn find_best_context_snippet(content: &str, target: &str) -> Option<String> {
    let file_lines: Vec<&str> = content.lines().collect();
    if file_lines.is_empty() {
        return None;
    }
    let query_lines: Vec<&str> = target
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if query_lines.is_empty() {
        return None;
    }

    let anchor = query_lines[0];
    let anchor_tokens: Vec<&str> = anchor
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|t| t.len() >= 2)
        .collect();

    let mut best_idx: Option<usize> = None;
    let mut best_score: usize = 0;

    for (idx, line) in file_lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut score = 0usize;
        if trimmed == anchor {
            score += 100;
        } else if trimmed.contains(anchor) || anchor.contains(trimmed) {
            score += 50;
        } else {
            for tok in &anchor_tokens {
                if trimmed.contains(tok) {
                    score += tok.len().min(8);
                }
            }
        }
        // Bonus if subsequent query lines also appear nearby
        if score > 0 && query_lines.len() > 1 {
            let lookahead_end = (idx + query_lines.len() + 3).min(file_lines.len());
            for q in &query_lines[1..query_lines.len().min(4)] {
                if file_lines[idx + 1..lookahead_end]
                    .iter()
                    .any(|fl| fl.trim().contains(q) || q.contains(fl.trim()))
                {
                    score += 20;
                }
            }
        }
        if score > best_score {
            best_score = score;
            best_idx = Some(idx);
        }
    }

    let center = best_idx?;
    if best_score < 3 {
        return None;
    }

    let start = center.saturating_sub(2);
    let end = (center + query_lines.len().clamp(3, 8)).min(file_lines.len());
    let width = format!("{end}").len().max(3);
    let mut out = String::new();
    for (offset, line) in file_lines[start..end].iter().enumerate() {
        let line_no = start + offset + 1;
        out.push_str(&format!("{line_no:>width$} | {line}\n"));
    }
    Some(out.trim_end().to_string())
}
