//! Shared formatters and path helpers.
use std::path::PathBuf;

/// Claude home (`~/.claude`), respecting $HOME / dirs.
pub fn claude_home() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".claude"))
}

/// Bytes -> "1.5 KB" / "5.0 MB" (binary units, 1 decimal above KB).
pub fn human_bytes(n: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    format!("{v:.1} {}", U[i])
}

/// Seconds -> compact "45s" / "1m" / "3h" / "2d".
pub fn human_duration(secs: u64) -> String {
    match secs {
        0..=59 => format!("{secs}s"),
        60..=3599 => format!("{}m", secs / 60),
        3600..=86399 => format!("{}h", secs / 3600),
        _ => format!("{}d", secs / 86400),
    }
}

/// "3m ago" for a past epoch-seconds timestamp, "now" within a few seconds,
/// and an em-dash when there's no timestamp at all.
pub fn ago(now: i64, ts: Option<i64>) -> String {
    match ts {
        None => "—".to_string(),
        Some(t) if now - t < 5 => "now".to_string(),
        Some(t) => format!("{} ago", human_duration((now - t) as u64)),
    }
}

/// Truncate `s` to at most `max` chars, ending in `…` if it was cut.
pub fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{cut}…")
}

/// 12345 -> "12,345".
pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in b.iter().enumerate() {
        if i > 0 && (b.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*c as char);
    }
    out
}

/// Strip a leading "claude-" prefix so model names fit narrow columns.
pub fn short_model(name: &str) -> String {
    name.strip_prefix("claude-").unwrap_or(name).to_string()
}

/// Compact, human model name for a table column: `claude-opus-5-5` ->
/// `opus 5.5`, `claude-3-5-sonnet-20241022` -> `sonnet 3.5`,
/// `claude-fable-5-2[1m]` -> `fable 5.2`. A bare alias (`opus`) or an id from
/// another vendor passes through unchanged.
pub fn model_label(id: &str) -> String {
    let id = id.trim();
    let base = id.split('[').next().unwrap_or(id);
    let Some(rest) = base.strip_prefix("claude-") else {
        return base.to_string();
    };
    let mut family = Vec::new();
    let mut version = Vec::new();
    for part in rest.split('-') {
        let numeric = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        match (numeric, part.len()) {
            // A trailing release date (`20241022`), not a version number.
            (true, 6..) => {}
            (true, _) => version.push(part),
            (false, _) if part != "latest" => family.push(part),
            _ => {}
        }
    }
    match (family.is_empty(), version.is_empty()) {
        (true, _) => rest.to_string(),
        (false, true) => family.join("-"),
        (false, false) => format!("{} {}", family.join("-"), version.join(".")),
    }
}

/// Display string for a job's worktree: branch (sans redundant `worktree-` prefix),
/// else the worktree folder name, else "—".
pub fn worktree_label(branch: Option<&str>, path: Option<&str>) -> String {
    // Prefer the worktree FOLDER name: it's what `git worktree list` and the
    // Worktrees widget show, so the Jobs "Worktree" column matches it exactly.
    if let Some(p) = path {
        if let Some(name) = std::path::Path::new(p).file_name().and_then(|s| s.to_str()) {
            if !name.is_empty() {
                return name.strip_prefix("worktree-").unwrap_or(name).to_string();
            }
        }
    }
    if let Some(b) = branch {
        if !b.is_empty() {
            return b.strip_prefix("worktree-").unwrap_or(b).to_string();
        }
    }
    "—".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_labels_are_compact() {
        assert_eq!(model_label("claude-opus-5-5"), "opus 5.5");
        assert_eq!(model_label("claude-fable-5-2[1m]"), "fable 5.2");
        assert_eq!(model_label("claude-haiku-5-5-20261001"), "haiku 5.5");
        assert_eq!(model_label("claude-3-5-sonnet-20241022"), "sonnet 3.5");
        assert_eq!(model_label("claude-3-opus-latest"), "opus 3");
        assert_eq!(model_label("opus"), "opus");
        assert_eq!(model_label("gpt-5"), "gpt-5");
        assert_eq!(model_label(""), "");
    }
    #[test]
    fn bytes_human() {
        assert_eq!(human_bytes(0), "0 B");
        assert_eq!(human_bytes(1536), "1.5 KB");
        assert_eq!(human_bytes(5 * 1024 * 1024), "5.0 MB");
    }
    #[test]
    fn duration_human() {
        assert_eq!(human_duration(45), "45s");
        assert_eq!(human_duration(90), "1m");
        assert_eq!(human_duration(3 * 3600 + 120), "3h");
    }
    #[test]
    fn ago_and_ellipsize() {
        assert_eq!(ago(1000, None), "—");
        assert_eq!(ago(1000, Some(998)), "now");
        assert_eq!(ago(1000, Some(1010)), "now"); // clock skew never goes negative
        assert_eq!(ago(1000, Some(880)), "2m ago");
        assert_eq!(ago(90_000, Some(0)), "1d ago");
        assert_eq!(ellipsize("short", 10), "short");
        assert_eq!(ellipsize("a long sentence", 7), "a long…");
        assert_eq!(ellipsize("añb", 2), "a…"); // counts chars, not bytes
    }
    #[test]
    fn thousands_sep() {
        assert_eq!(thousands(12345), "12,345");
    }
    #[test]
    fn worktree_label_prefers_folder_and_strips_prefix() {
        assert_eq!(worktree_label(Some("worktree-x"), None), "x");
        assert_eq!(worktree_label(Some("feat/demo"), None), "feat/demo");
        assert_eq!(worktree_label(None, Some("/repo/.claude/worktrees/y")), "y");
        // Folder name wins over branch so Jobs matches the Worktrees widget.
        assert_eq!(
            worktree_label(Some("feature/goal"), Some("/r/.claude/worktrees/goal-m0")),
            "goal-m0"
        );
        assert_eq!(worktree_label(None, None), "—");
    }
}
