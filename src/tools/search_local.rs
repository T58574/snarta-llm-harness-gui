use crate::tools::security::{is_protected_path, resolve_user_path};
use globset::{GlobBuilder, GlobMatcher};
use regex::{Regex, RegexBuilder};
use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

pub const MAX_FILE_SIZE_FOR_GREP: u64 = 2 * 1024 * 1024; // 2 MB
const MAX_FILE_SIZE_FOR_LINE_COUNT: u64 = 5 * 1024 * 1024; // 5 MB

pub fn harness_glob(
    cwd: &Path,
    life_dir: &Path,
    pattern: &str,
    sub_path: Option<&str>,
    limit: usize,
) -> io::Result<String> {
    let base_dir = resolve_user_path(cwd, life_dir, sub_path.unwrap_or("."))?;
    if !base_dir.exists() || !base_dir.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "DIRECTORY_NOT_FOUND: '{}' is not a valid directory",
                base_dir.display()
            ),
        ));
    }

    // Normalize separators: Windows agents might pass `src\*.rs`.
    let pat = {
        let trimmed = pattern.trim();
        if trimmed.is_empty() {
            "*".to_string()
        } else {
            trimmed.replace('\\', "/")
        }
    };

    let matcher = PatternMatcher::new(&pat)?;
    let mut results = Vec::new();

    collect_glob_entries(&base_dir, &base_dir, &matcher, 0, limit, &mut results)?;

    if results.is_empty() {
        return Ok(format!("No matches found for pattern '{pat}'."));
    }

    results.sort();
    let total = results.len();
    let suffix = if total >= limit {
        format!("\n... (showing first {limit} matches)")
    } else {
        String::new()
    };

    Ok(format!(
        "{}\nTotal matches: {total}{suffix}",
        results.join("\n")
    ))
}

/// Compiled glob matcher and tree traversal rules.
///
/// Semantics:
/// * pattern without `/` (`*.rs`, `main.rs`, `*`) matches filename at any depth (gitignore-style);
/// * pattern with `/` (`src/*.rs`, `**/*.rs`, `a/b/c.rs`) matches relative path from `base_dir`.
struct PatternMatcher {
    glob: GlobMatcher,
    match_basename: bool,
    /// Maximum traversal depth if pattern does not contain `**`.
    /// `None` indicates unbounded traversal (basename patterns and `**`).
    max_depth: Option<usize>,
    skip_hidden: bool,
    skip_build_dirs: bool,
}

impl PatternMatcher {
    fn new(pattern: &str) -> io::Result<Self> {
        let glob = GlobBuilder::new(pattern)
            // `*` and `?` must not cross `/`, otherwise `src/*.rs` would match `src/foo/bar.rs`.
            .literal_separator(true)
            // Separators already normalized `\` -> `/`; backslash escape not needed on Windows.
            .backslash_escape(false)
            .build()
            .map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("INVALID_GLOB_PATTERN: {e}"),
                )
            })?
            .compile_matcher();

        let match_basename = !pattern.contains('/');
        let has_recursive = pattern.contains("**");
        let max_depth = if match_basename || has_recursive {
            None
        } else {
            Some(pattern.split('/').filter(|s| !s.is_empty()).count())
        };
        let skip_hidden = !pattern.split('/').any(|s| s.starts_with('.'));
        let skip_build_dirs = !pattern.contains("target") && !pattern.contains("node_modules");

        Ok(Self {
            glob,
            match_basename,
            max_depth,
            skip_hidden,
            skip_build_dirs,
        })
    }

    fn matches(&self, rel_path: &str, file_name: &str) -> bool {
        if self.match_basename {
            self.glob.is_match(file_name)
        } else {
            self.glob.is_match(rel_path)
        }
    }
}

fn collect_glob_entries(
    root: &Path,
    dir: &Path,
    matcher: &PatternMatcher,
    depth: usize,
    limit: usize,
    results: &mut Vec<String>,
) -> io::Result<()> {
    if results.len() >= limit {
        return Ok(());
    }

    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if depth == 0 => return Err(e),
        Err(_) => return Ok(()),
    };

    for entry in entries.flatten() {
        if results.len() >= limit {
            break;
        }

        let path = entry.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();

        if matcher.skip_hidden && name.starts_with('.') {
            continue;
        }
        if matcher.skip_build_dirs && (name == "target" || name == "node_modules") {
            continue;
        }

        // `file_type()` from readdir is cheaper than `path.is_dir()` + `metadata()`,
        // and avoids traversing symlinks (prevents cycles).
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }

        let rel = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");

        let is_match = matcher.matches(&rel, &name);

        if file_type.is_dir() {
            if is_match {
                results.push(format!("{rel}/"));
            }
            let may_descend = match matcher.max_depth {
                None => true,
                Some(max) => depth + 1 < max,
            };
            if may_descend {
                let _ = collect_glob_entries(root, &path, matcher, depth + 1, limit, results);
            }
        } else if file_type.is_file() && is_match {
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if size < MAX_FILE_SIZE_FOR_LINE_COUNT {
                match fs::read_to_string(&path) {
                    Ok(c) => {
                        let lines = c.lines().count();
                        results.push(format!("{rel} ({lines} lines, {size} bytes)"));
                    }
                    Err(_) => results.push(format!("{rel} ({size} bytes)")),
                }
            } else {
                results.push(format!("{rel} ({size} bytes)"));
            }
        }
    }

    Ok(())
}

pub fn harness_grep(
    cwd: &Path,
    life_dir: &Path,
    query: &str,
    sub_path: Option<&str>,
    glob_filter: Option<&str>,
    limit: usize,
    max_bytes: u64,
) -> io::Result<String> {
    let clean_query = query.trim();
    if clean_query.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "query is required",
        ));
    }
    let clean_glob = glob_filter
        .map(str::trim)
        .filter(|g| !g.is_empty());

    let base_dir = resolve_user_path(cwd, life_dir, sub_path.unwrap_or("."))?;
    if !base_dir.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("PATH_NOT_FOUND: '{}' does not exist", base_dir.display()),
        ));
    }

    if let Ok(rg_result) = run_ripgrep(&base_dir, clean_query, clean_glob, limit) {
        if rg_result.trim().is_empty() {
            return Ok(format!(
                "No matches found for query \"{clean_query}\"."
            ));
        }
        return Ok(cap_grep_output(&rg_result, limit, max_bytes as usize));
    }

    let matcher = compile_grep_matcher(clean_query)?;

    let glob_matcher = clean_glob
        .map(|g| {
            GlobBuilder::new(&g.replace('\\', "/"))
                .literal_separator(true)
                .backslash_escape(false)
                .build()
                .map(|b| b.compile_matcher())
        })
        .transpose()
        .map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("INVALID_GLOB_PATTERN: {e}"),
            )
        })?;

    let mut matches = Vec::new();
    if base_dir.is_file() {
        let root = base_dir.parent().unwrap_or(&base_dir);
        grep_single_file(root, &base_dir, &matcher, limit, &mut matches);
    } else {
        walk_and_grep(
            &base_dir,
            &base_dir,
            &matcher,
            glob_matcher.as_ref(),
            limit,
            &mut matches,
        )?;
    }

    if matches.is_empty() {
        return Ok(format!(
            "No matches found for query \"{clean_query}\"."
        ));
    }

    let joined = matches.join("\n");
    Ok(cap_grep_output(&joined, limit, max_bytes as usize))
}

fn compile_grep_matcher(query: &str) -> io::Result<Regex> {
    if let Ok(re) = RegexBuilder::new(query).build() {
        return Ok(re);
    }
    // Fall back to literal match when the caller passed unescaped regex
    // metacharacters (e.g. `foo(bar`).
    RegexBuilder::new(&regex::escape(query))
        .build()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, format!("INVALID_QUERY: {e}")))
}

/// Caps total grep output lines, per-line length (to keep minified files out of context),
/// and total output bytes.
pub fn cap_grep_output(raw: &str, max_lines: usize, max_bytes: usize) -> String {
    const MAX_LINE_CHARS: usize = 300;
    let byte_cap = max_bytes.max(2048);
    let mut kept = Vec::new();
    let mut total_bytes = 0usize;
    let mut total_lines = 0usize;
    let mut truncated_reason: Option<String> = None;

    for line in raw.lines() {
        if line.trim().is_empty() {
            continue;
        }
        total_lines += 1;
        if kept.len() >= max_lines {
            truncated_reason = Some(format!("showing first {max_lines} matches"));
            continue;
        }
        let formatted: String = if line.chars().count() > MAX_LINE_CHARS {
            let head: String = line.chars().take(MAX_LINE_CHARS).collect();
            format!("{head}… [line truncated]")
        } else {
            line.to_string()
        };
        if total_bytes + formatted.len() + 1 > byte_cap && !kept.is_empty() {
            truncated_reason = Some(format!("output capped at {byte_cap} bytes"));
            break;
        }
        total_bytes += formatted.len() + 1;
        kept.push(formatted);
    }

    let shown = kept.len();
    let mut out = kept.join("\n");
    if let Some(reason) = truncated_reason {
        out.push_str(&format!("\n... ({reason}; narrow with `path` or `glob`)"));
    } else {
        out.push_str(&format!("\nTotal matches: {shown}"));
    }
    let _ = total_lines;
    out
}

fn run_ripgrep(
    base_dir: &Path,
    query: &str,
    glob_filter: Option<&str>,
    limit: usize,
) -> io::Result<String> {
    let mut cmd = Command::new("rg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let per_file_cap = limit.min(25);
    cmd.arg("--line-number")
        .arg("--no-heading")
        .arg("--color=never")
        .arg("--max-columns=300")
        .arg("--max-columns-preview")
        .arg("--max-count")
        .arg(format!("{per_file_cap}"));
    if let Some(g) = glob_filter {
        cmd.arg("--glob").arg(g);
    }
    if base_dir.is_file() {
        let parent = base_dir.parent().unwrap_or_else(|| Path::new("."));
        let file_name = base_dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(".");
        cmd.current_dir(parent).arg("-e").arg(query).arg(file_name);
    } else {
        cmd.current_dir(base_dir).arg("-e").arg(query).arg(".");
    }

    let output = cmd.output()?;
    // ripgrep exit codes: 0 = matches found, 1 = no matches, >=2 = error.
    match output.status.code() {
        Some(0) | Some(1) => Ok(String::from_utf8_lossy(&output.stdout).to_string()),
        _ => Err(io::Error::other("rg failed")),
    }
}

fn grep_single_file(
    root: &Path,
    path: &Path,
    matcher: &Regex,
    limit: usize,
    results: &mut Vec<String>,
) {
    if results.len() >= limit || is_protected_path(path) {
        return;
    }
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() > 2 * 1024 * 1024 {
        return;
    }
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");
    for (idx, line) in content.lines().enumerate() {
        if results.len() >= limit {
            break;
        }
        if matcher.is_match(line) {
            results.push(format!("{}:{}: {}", rel, idx + 1, line.trim()));
        }
    }
}

fn walk_and_grep(
    root: &Path,
    dir: &Path,
    matcher: &Regex,
    glob_matcher: Option<&GlobMatcher>,
    limit: usize,
    results: &mut Vec<String>,
) -> io::Result<()> {
    if results.len() >= limit {
        return Ok(());
    }

    if is_protected_path(dir) {
        return Ok(());
    }

    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if dir == root => return Err(e),
        Err(_) => return Ok(()),
    };

    for entry in entries.flatten() {
        if results.len() >= limit {
            break;
        }

        let p = entry.path();
        let name = p.file_name().unwrap_or_default().to_string_lossy();

        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }

        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }

        if file_type.is_dir() {
            let _ = walk_and_grep(root, &p, matcher, glob_matcher, limit, results);
        } else if file_type.is_file() {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            if let Some(m) = glob_matcher
                && !m.is_match(&rel)
                && !m.is_match(name.as_ref())
            {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.len() > MAX_FILE_SIZE_FOR_GREP {
                continue;
            }
            let content = match fs::read_to_string(&p) {
                Ok(c) => c,
                Err(_) => continue,
            };

            for (idx, line) in content.lines().enumerate() {
                if matcher.is_match(line) {
                    let line_no = idx + 1;
                    let trimmed = line.trim();
                    results.push(format!("{rel}:{line_no}: {trimmed}"));
                    if results.len() >= limit {
                        break;
                    }
                }
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_grep_supports_regex_and_literal_fallback() {
        let dir = std::env::temp_dir().join(format!(
            "snarta_grep_regex_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sample.rs");
        fs::write(
            &file,
            "fn save_config() {}\nfn load_or_create() {}\ncfg.save(&p);\nfoo(bar\n",
        )
        .unwrap();

        let alt = compile_grep_matcher(r"save_config|load_or_create").unwrap();
        let mut out = Vec::new();
        walk_and_grep(&dir, &dir, &alt, None, 20, &mut out).unwrap();
        assert_eq!(out.len(), 2);

        let escaped = compile_grep_matcher(r"\.save\(").unwrap();
        let mut out = Vec::new();
        grep_single_file(&dir, &file, &escaped, 20, &mut out);
        assert_eq!(out.len(), 1);
        assert!(out[0].contains("cfg.save(&p);"));

        let invalid = compile_grep_matcher("foo(bar").unwrap();
        let mut out = Vec::new();
        grep_single_file(&dir, &file, &invalid, 20, &mut out);
        assert_eq!(out.len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}