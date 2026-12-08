use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

pub const DANGEROUS_CMD_PATTERNS: &[&str] = &[
    "format ",
    "diskpart",
    "cipher /w",
    "del /s",
    "del /f /s",
    "rd /s",
    "rmdir /s",
    "remove-item -recurse",
    "rm -rf /",
    "rm -rf /*",
    "rm -rf ~",
    "rm -rf c:",
    "bcdedit",
    "vssadmin delete",
    "wbadmin delete",
    "reg delete hklm",
    "reg delete hkcu\\software\\microsoft\\windows",
    "shutdown",
    "restart-computer",
    "stop-computer",
    "mkfs",
    "dd if=",
    ":(){ :|:& };:",
];

pub const PROTECTED_DELETE_DIRS: &[&str] = &[
    "c:/windows",
    "c:/program files",
    "c:/program files (x86)",
    "c:/programdata",
    "/bin",
    "/sbin",
    "/usr",
    "/etc",
    "/boot",
    "/lib",
    "/proc",
    "/sys",
    "/dev",
];

fn matches_command_pattern(norm: &str, pat: &str) -> bool {
    let starts_with_alnum = pat.chars().next().is_some_and(char::is_alphanumeric);
    if !starts_with_alnum {
        return norm.contains(pat);
    }
    let ends_with_alnum = pat.chars().last().is_some_and(char::is_alphanumeric);

    let mut search_from = 0;
    while let Some(rel) = norm[search_from..].find(pat) {
        let start = search_from + rel;
        let end = start + pat.len();

        let before_ok = match norm[..start].chars().next_back() {
            None => true,
            Some(c) => matches!(c, ' ' | ';' | '|' | '&' | '(' | '`'),
        };
        let after_ok = if !ends_with_alnum {
            true
        } else {
            match norm[end..].chars().next() {
                None => true,
                Some(c) => matches!(c, ' ' | ';' | '|' | '&' | ')' | '/' | '-' | '.'),
            }
        };

        if before_ok && after_ok {
            return true;
        }
        search_from = start + 1;
    }
    false
}

pub fn is_dangerous_command(cmd: &str) -> Option<&'static str> {
    let norm: String = cmd
        .to_ascii_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    DANGEROUS_CMD_PATTERNS
        .iter()
        .find(|&&pat| matches_command_pattern(&norm, pat))
        .copied()
}

fn normalize_lexical_for_check(raw: &str) -> String {
    let mut s = raw.replace('\\', "/").to_ascii_lowercase();
    if let Some(rest) = s.strip_prefix("//?/") {
        s = rest.to_string();
    }
    let mut parts: Vec<&str> = Vec::new();
    for seg in s.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.len() > 1 || (parts.len() == 1 && !parts[0].ends_with(':')) {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    if s.starts_with('/') {
        format!("/{}", parts.join("/"))
    } else {
        parts.join("/")
    }
}

fn matches_protected_dir(norm: &str) -> bool {
    let trimmed = norm.trim_end_matches('/');
    if trimmed.is_empty() || trimmed == "/" || trimmed == "c:" || trimmed == "d:" {
        return true;
    }
    PROTECTED_DELETE_DIRS
        .iter()
        .any(|&d| trimmed == d || trimmed.starts_with(&format!("{d}/")))
}

pub fn is_protected_path(target: &Path) -> bool {
    let lexical = normalize_lexical_for_check(&target.to_string_lossy());
    if matches_protected_dir(&lexical) {
        return true;
    }
    if let Ok(canon) = fs::canonicalize(target) {
        let canon_norm = normalize_lexical_for_check(&canon.to_string_lossy());
        if matches_protected_dir(&canon_norm) {
            return true;
        }
    }
    false
}

/// Strips Windows extended-length verbatim prefixes (`\\?\` or `//?/`) so paths remain
/// compatible with mixed-separator joins, `read_dir`, and model-facing tool outputs.
pub fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| s.strip_prefix("//?/UNC/"))
    {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\").or_else(|| s.strip_prefix("//?/")) {
        return PathBuf::from(rest);
    }
    path
}

fn expand_windows_env_prefix(raw: &str) -> String {
    for var in ["LOCALAPPDATA", "APPDATA", "USERPROFILE"] {
        let needle = format!("%{var}%");
        if raw.len() >= needle.len() && raw[..needle.len()].eq_ignore_ascii_case(&needle) {
            if let Ok(val) = std::env::var(var) {
                return format!("{val}{}", &raw[needle.len()..]);
            }
        }
    }
    raw.to_string()
}

pub fn resolve_user_path(cwd: &Path, life_dir: &Path, raw: &str) -> io::Result<PathBuf> {
    let unquoted = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim();
    let expanded = expand_windows_env_prefix(unquoted);
    let stripped_buf = strip_verbatim_prefix(PathBuf::from(&expanded));
    let stripped = stripped_buf.to_string_lossy();
    let clean_cwd = strip_verbatim_prefix(cwd.to_path_buf());
    let clean_life = strip_verbatim_prefix(life_dir.to_path_buf());

    let t = stripped.replace('\\', "/");
    if t.is_empty() || t == "." {
        return Ok(clean_cwd);
    }
    let to_native = |s: &str| {
        if cfg!(windows) {
            s.replace('/', "\\")
        } else {
            s.to_string()
        }
    };
    if t == "~" || t.starts_with("~/") {
        let h = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .map(strip_verbatim_prefix)
            .unwrap_or_else(|| clean_cwd.clone());
        return Ok(if t == "~" {
            h
        } else {
            h.join(to_native(&t[2..]))
        });
    }
    if let Some(sub) = t.strip_prefix("life/") {
        return Ok(clean_life.join(to_native(sub)));
    }
    let normalized = to_native(&t);
    let p = PathBuf::from(&normalized);
    let is_win_drive = t.len() >= 2
        && t.as_bytes()[0].is_ascii_alphabetic()
        && t.as_bytes()[1] == b':';
    if p.is_absolute() || is_win_drive {
        return Ok(p);
    }
    let in_cwd = clean_cwd.join(&normalized);
    if in_cwd.exists() {
        return Ok(in_cwd);
    }
    let in_life = clean_life.join(&normalized);
    if in_life.exists() {
        return Ok(in_life);
    }
    Ok(in_cwd)
}

pub fn resolve_inside_life(life_dir: &Path, user_rel: &str) -> io::Result<PathBuf> {
    let trimmed = user_rel.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains(':') {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "invalid path",
        ));
    }
    let rel = Path::new(&trimmed);
    if rel
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "path escapes life/",
        ));
    }
    fs::create_dir_all(life_dir)?;
    let cl = fs::canonicalize(life_dir)?;
    let cand = cl.join(rel);

    // Reject any symlink along the relative path inside life/ (including dangling symlinks)
    let mut cur = cl.clone();
    for comp in rel.components() {
        cur.push(comp);
        if let Ok(meta) = fs::symlink_metadata(&cur)
            && meta.file_type().is_symlink()
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "symlinks are not allowed inside life/",
            ));
        }
    }

    let mut check = cand.as_path();
    while !check.exists() {
        check = check
            .parent()
            .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "invalid path"))?;
    }
    if !fs::canonicalize(check)?.starts_with(&cl) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "path escapes life/",
        ));
    }
    Ok(cand)
}
