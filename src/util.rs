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
        if i > 0 && (b.len() - i).is_multiple_of(3) {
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

/// Lexically normalise an absolute path: drop `.`, resolve `..`, collapse `//`.
pub fn normalize_path(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    format!("/{}", parts.join("/"))
}

/// Absolute paths an agent's tool call refers to: any absolute (or `~/`)
/// token, plus `cd` targets, which may be relative (`cd ../repo-feature`) and
/// are resolved against `cwd` and any earlier `cd` in the same text. Used to
/// tell which worktree an agent is really working in when its session stays
/// rooted in the main checkout.
pub fn paths_in(text: &str, cwd: &str) -> Vec<String> {
    let home = dirs::home_dir().map(|h| h.to_string_lossy().into_owned());
    let resolve = |tok: &str| -> Option<String> {
        let tok = tok.trim_end_matches([',', ';', ':', ')', ']', '}', '.']);
        if tok.len() < 2 || tok.contains("://") {
            return None;
        }
        if tok.starts_with('/') {
            Some(normalize_path(tok))
        } else if let (Some(rest), Some(h)) = (tok.strip_prefix("~/"), &home) {
            Some(normalize_path(&format!("{h}/{rest}")))
        } else {
            None
        }
    };
    let mut out = Vec::new();
    let mut base = cwd.to_string();
    let toks: Vec<&str> = text
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '=' | '(' | '[' | '{' | '<' | '>')
        })
        .filter(|t| !t.is_empty())
        .collect();
    let mut i = 0;
    while i < toks.len() {
        let tok = toks[i];
        if tok == "cd" || tok.ends_with("&&cd") || tok.ends_with(";cd") {
            if let Some(&target) = toks.get(i + 1) {
                let target = target.trim_end_matches([';', '&', '|', ')']);
                let abs = resolve(target).or_else(|| {
                    (!base.is_empty() && !target.starts_with('-') && !target.is_empty())
                        .then(|| normalize_path(&format!("{base}/{target}")))
                });
                if let Some(abs) = abs {
                    base = abs.clone();
                    out.push(abs);
                }
                i += 2;
                continue;
            }
        }
        if let Some(abs) = resolve(tok) {
            out.push(abs);
        }
        i += 1;
    }
    out
}

/// The git checkout (main or worktree) a path belongs to: the nearest
/// ancestor holding a `.git` entry. `None` outside any checkout. Cached per
/// directory, since agents touch the same trees over and over.
pub fn git_root(path: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut dir = std::path::Path::new(path);
    // A file path (existing or not) is looked up by its directory.
    if !dir.is_dir() {
        dir = dir.parent()?;
    }
    let key = dir.to_string_lossy().into_owned();
    if let Some(hit) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return hit;
    }
    // Resolved to its real path, as git reports worktrees: on macOS `/tmp` is a
    // link to `/private/tmp`, and agents use either spelling.
    let found = dir.ancestors().find(|d| d.join(".git").exists()).map(|d| {
        std::fs::canonicalize(d)
            .unwrap_or_else(|_| d.to_path_buf())
            .to_string_lossy()
            .into_owned()
    });
    if let Ok(mut c) = cache.lock() {
        if c.len() > 4096 {
            c.clear();
        }
        c.insert(key, found.clone());
    }
    found
}

/// Folders that hold build output, dependencies or caches. A path in one says
/// nothing about where an agent is working: agents point `CARGO_TARGET_DIR`
/// at the main checkout's `target`, clear caches, and so on.
const NOT_WORK: [&str; 8] = [
    "target",
    "node_modules",
    ".git",
    ".venv",
    "venv",
    "__pycache__",
    ".cargo",
    ".next",
];

/// Map touched paths to the checkouts they're in, dropping paths in no
/// checkout and paths inside build-output or cache folders.
pub fn checkouts_of(paths: &[String]) -> Vec<String> {
    paths
        .iter()
        .filter(|p| !p.split('/').any(|c| NOT_WORK.contains(&c)))
        .filter_map(|p| git_root(p))
        .collect()
}

/// Pull-request numbers in GitHub PR links (`github.com/o/r/pull/42`) in
/// `text`, in order of appearance. For tools that don't record their PRs
/// (Codex, Grok Build), the links they post in their messages.
pub fn pr_numbers(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("/pull/") {
        let before = &rest[..i];
        let after = &rest[i + 6..];
        let n: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !n.is_empty()
            && before
                .rsplit(char::is_whitespace)
                .next()
                .unwrap_or("")
                .contains("github.com")
        {
            out.push(n);
        }
        rest = after;
    }
    out
}

/// Add `new` PR numbers to `prs`, keeping first-seen order and no repeats.
pub fn merge_prs(prs: &mut Vec<String>, new: Vec<String>) {
    for n in new {
        if !prs.contains(&n) {
            prs.push(n);
        }
    }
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
    fn paths_in_finds_absolute_paths_and_cd_targets() {
        let cmd = "git fetch origin && git worktree add -b feat/x ../repo-x origin/main && cd ../repo-x && cargo test --manifest-path=/r/Cargo.toml; cat \"/a/b c.rs\"";
        let got = paths_in(cmd, "/dev/repo");
        assert_eq!(got, vec!["/dev/repo-x", "/r/Cargo.toml", "/a/b"]);
        // `cd` chains build on each other; `cd -` and URLs are ignored.
        assert_eq!(
            paths_in("cd sub && cd ./deeper", "/w"),
            vec!["/w/sub", "/w/sub/deeper"]
        );
        assert!(paths_in("cd - && curl https://x.io/a", "/w").is_empty());
        assert_eq!(normalize_path("/a/./b/../c//d/"), "/a/c/d");
    }
    #[test]
    fn git_root_finds_the_enclosing_checkout() {
        let base = std::env::temp_dir().join(format!("cockpit-gitroot-{}", std::process::id()));
        let wt = base.join("repo/.claude/worktrees/alpha");
        std::fs::create_dir_all(base.join("repo/.git")).unwrap();
        std::fs::create_dir_all(wt.join("src")).unwrap();
        std::fs::write(wt.join(".git"), "gitdir: x").unwrap(); // worktrees have a .git file
                                                               // Compare against real paths (the temp dir itself may sit behind a link).
        let s = |p: &std::path::Path| {
            std::fs::canonicalize(p)
                .unwrap_or_else(|_| p.to_path_buf())
                .to_string_lossy()
                .into_owned()
        };
        let repo = s(&base.join("repo"));
        assert_eq!(git_root(&s(&wt.join("src/lib.rs"))), Some(s(&wt)));
        assert_eq!(
            git_root(&s(&base.join("repo/README.md"))),
            Some(repo.clone())
        );
        assert_eq!(git_root(&format!("{repo}/not/yet/created.rs")), Some(repo));
        assert_eq!(git_root(&s(&base.join("outside.txt"))), None);
        // Build output and caches in the main checkout don't count as work there.
        let touched = vec![
            s(&wt.join("src/lib.rs")),
            format!("{}/target/debug/incremental", s(&base.join("repo"))),
            format!("{}/node_modules/x", s(&base.join("repo"))),
        ];
        assert_eq!(checkouts_of(&touched), vec![s(&wt)]);
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn pr_numbers_come_from_github_pull_links() {
        let t = "Opened [#12](https://github.com/o/r/pull/12) and https://github.com/o/r/pull/15/files; see also /pull/9 and PR #3.";
        assert_eq!(pr_numbers(t), vec!["12", "15"]);
        let mut prs = vec!["12".to_string()];
        merge_prs(&mut prs, pr_numbers(t));
        assert_eq!(prs, vec!["12", "15"]);
    }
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
