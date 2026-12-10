//! Git data gathering for worktree health.

/// Parse `git diff --shortstat` output into `(insertions, deletions)`.
/// Mirrors the Python `shortstat()` regex behaviour: missing numbers are 0.
pub fn parse_shortstat(s: &str) -> (u32, u32) {
    let grab = |needle: &str| -> u32 {
        s.split(',')
            .find(|part| part.contains(needle))
            .and_then(|part| part.split_whitespace().next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0)
    };
    (grab("insertion"), grab("deletion"))
}

use std::process::Command;

/// Where a worktree is in its life, combining git state with the agents on it.
/// Declaration order is the dashboard sort order (what needs you first, dead last).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Stage {
    /// An agent on this worktree is waiting for you.
    NeedsYou,
    /// An agent is actively working here.
    Working,
    /// An agent finished (or is idle) and left unmerged work — yours to review.
    Review,
    /// Unmerged work, nobody on it, but touched recently.
    #[default]
    Parked,
    /// Unmerged work, nobody on it, untouched for `stale_days` — probably dead.
    Stale,
    /// Everything here is already in the base branch — safe to remove.
    Merged,
    /// No commits and no changes — nothing here at all.
    Empty,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Stage::NeedsYou => "needs you",
            Stage::Working => "working",
            Stage::Review => "review",
            Stage::Parked => "parked",
            Stage::Stale => "stale",
            Stage::Merged => "merged",
            Stage::Empty => "empty",
        }
    }
    /// Stale/merged/empty: nothing is happening here and it's a cleanup candidate.
    pub fn is_dead(self) -> bool {
        matches!(self, Stage::Stale | Stage::Merged | Stage::Empty)
    }
}

/// An agent attached to a worktree (filled in by `collect::link`).
#[derive(Debug, Clone, PartialEq)]
pub struct AgentRef {
    pub name: String,
    pub stage: crate::collect::jobs::AgentStage,
}

/// What a Worktrees row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowKind {
    /// A linked worktree of this repo (from `git worktree list`).
    #[default]
    Worktree,
    /// The repo's main checkout, listed while an agent is working in it.
    Main,
    /// A checkout outside this repo that an agent is working in.
    External,
}

/// One worktree's health snapshot.
#[derive(Debug, Clone, Default)]
pub struct Worktree {
    /// Linked worktree, or a row standing in for the main checkout or an
    /// outside checkout (those carry no git counts).
    pub kind: RowKind,
    pub name: String,
    pub path: String,
    pub branch: String,
    pub ahead: u32,
    pub dirty: u32,
    pub committed: (u32, u32),
    pub uncommitted: (u32, u32),
    pub age: String,
    /// Epoch seconds of the last commit on this worktree's HEAD.
    pub last_commit: Option<i64>,
    /// Newest mtime among uncommitted files (`None` when clean) — catches an
    /// agent that is editing but hasn't committed yet.
    pub last_change: Option<i64>,
    /// The branch adds nothing the base branch (`origin/main`, else `main`)
    /// doesn't already have — i.e. it was merged, squash-merged, or never diverged.
    pub landed: bool,
    /// The branch's open pull request, from `collect::prs`.
    pub pr: Option<crate::collect::prs::Pr>,
    // ── derived by `collect::link` from the agents list ──────────────────────
    /// Agents working in this worktree, most relevant first.
    pub agents: Vec<AgentRef>,
    /// Which tool made this worktree (`Claude Code`, `Codex`, `Grok Build`,
    /// `Cursor`), or empty when it can't be told. Set by `collect::link`.
    pub created_in: String,
    pub stage: Stage,
    /// Most recent sign of life: commit, uncommitted edit, or agent update.
    pub last_active: Option<i64>,
}

/// Run a git command, returning trimmed stdout (empty string on any failure).
pub(crate) fn git(args: &[&str]) -> String {
    Command::new("git")
        .args(args)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// The branch checked out at `path` (empty if detached or not a checkout).
pub fn head_branch(path: &str) -> String {
    git(&["-C", path, "branch", "--show-current"])
        .trim()
        .to_string()
}

/// Repository top-level directory.
pub fn repo_root() -> String {
    git(&["rev-parse", "--show-toplevel"]).trim().to_string()
}

/// `git fetch origin --quiet` (best-effort; ignores failure, same as Python).
pub fn fetch_origin(root: &str) {
    let _ = Command::new("git")
        .args(["-C", root, "fetch", "origin", "--quiet"])
        .output();
}

/// Gather every non-main worktree, ranked: ahead first, then dirty, then clean.
pub fn gather_worktrees(root: &str) -> Vec<Worktree> {
    let porc = git(&["-C", root, "worktree", "list", "--porcelain"]);
    let mut paths: Vec<(String, Option<String>)> = Vec::new();
    let mut cur_path: Option<String> = None;
    let mut cur_branch: Option<String> = None;
    for line in porc.lines() {
        if let Some(p) = line.strip_prefix("worktree ") {
            if let Some(prev) = cur_path.take() {
                paths.push((prev, cur_branch.take()));
            }
            cur_path = Some(p.to_string());
            cur_branch = None;
        } else if let Some(b) = line.strip_prefix("branch ") {
            cur_branch = Some(b.replace("refs/heads/", ""));
        }
    }
    if let Some(prev) = cur_path.take() {
        paths.push((prev, cur_branch.take()));
    }

    let base = base_ref(root);
    let mut rows: Vec<Worktree> = Vec::new();
    for (path, branch) in paths {
        let b = match branch {
            Some(ref b) if b != "main" => b.clone(),
            _ => continue,
        };
        let ahead: u32 = git(&["-C", &path, "rev-list", "--count", "main..HEAD"])
            .trim()
            .parse()
            .unwrap_or(0);
        let status = git(&["-C", &path, "status", "--porcelain"]);
        let dirty = status.lines().count() as u32;
        let last_change = newest_mtime(&path, &status);
        let committed = parse_shortstat(&git(&["-C", &path, "diff", "--shortstat", "main...HEAD"]));
        let uncommitted = parse_shortstat(&git(&["-C", &path, "diff", "--shortstat", "HEAD"]));
        // One call for both the epoch (sorting / stage) and the human string.
        let log = git(&["-C", &path, "log", "-1", "--format=%ct%x09%cr"]);
        let (ct, cr) = log.trim().split_once('\t').unwrap_or(("", ""));
        let last_commit: Option<i64> = ct.parse().ok();
        let age = cr.to_string();
        let landed = dirty == 0
            && base
                .as_ref()
                .is_some_and(|(r, tree)| has_landed(&path, r, tree));
        let name = std::path::Path::new(&path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone());
        rows.push(Worktree {
            name,
            path: path.clone(),
            branch: b,
            ahead,
            dirty,
            committed,
            uncommitted,
            age,
            last_commit,
            last_change,
            landed,
            ..Default::default()
        });
    }

    rows.sort_by_key(rank);
    rows
}

/// The branch worktrees are judged against for "already merged": `origin/main`
/// when it exists (PRs merge there before local `main` catches up), else `main`.
/// Returns `(ref, tree oid)`.
fn base_ref(root: &str) -> Option<(String, String)> {
    ["origin/main", "main"].iter().find_map(|r| {
        let tree = git(&[
            "-C",
            root,
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{r}^{{tree}}"),
        ]);
        let tree = tree.trim();
        (!tree.is_empty()).then(|| (r.to_string(), tree.to_string()))
    })
}

/// Has everything on this worktree's HEAD already landed in `base`?
///
/// True when HEAD has no commits `base` lacks, or when merging HEAD into `base`
/// would change nothing (`git merge-tree` yields `base`'s own tree) — which is
/// what a squash- or rebase-merged branch looks like even though its commits
/// still count as "ahead". Best-effort: an old git without `merge-tree
/// --write-tree`, or a conflicting merge, reads as "not landed".
fn has_landed(path: &str, base: &str, base_tree: &str) -> bool {
    let ahead = git(&["-C", path, "rev-list", "--count", &format!("{base}..HEAD")]);
    if ahead.trim() == "0" {
        return true;
    }
    let merged = git(&["-C", path, "merge-tree", "--write-tree", base, "HEAD"]);
    merged.lines().next().map(str::trim) == Some(base_tree)
}

/// The path named by one `git status --porcelain` line (the new name for renames).
pub fn porcelain_path(line: &str) -> Option<&str> {
    let rest = line.get(3..)?;
    let rest = rest.rsplit_once(" -> ").map(|(_, to)| to).unwrap_or(rest);
    let rest = rest.trim().trim_matches('"');
    (!rest.is_empty()).then_some(rest)
}

/// Newest modification time (epoch seconds) among the files `git status`
/// reports as changed. Capped so a huge untracked tree can't stall a refresh.
fn newest_mtime(worktree: &str, status: &str) -> Option<i64> {
    const MAX_FILES: usize = 200;
    status
        .lines()
        .take(MAX_FILES)
        .filter_map(porcelain_path)
        .filter_map(|p| {
            let m = std::fs::metadata(std::path::Path::new(worktree).join(p)).ok()?;
            let d = m
                .modified()
                .ok()?
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?;
            Some(d.as_secs() as i64)
        })
        .max()
}

/// Whole-repo git health vs origin/main.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoHealth {
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub stash: u32,
    pub dirty: u32,
    pub last_fetch_secs: Option<u64>,
}

/// Parse `git rev-list --left-right --count HEAD...origin/main` (`"ahead\tbehind"`) -> (ahead, behind).
pub fn parse_ahead_behind(s: &str) -> (u32, u32) {
    let mut it = s.split_whitespace();
    let ahead = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let behind = it.next().and_then(|x| x.parse().ok()).unwrap_or(0);
    (ahead, behind)
}

fn fetch_head_age(root: &str) -> Option<u64> {
    let rel = git(&["-C", root, "rev-parse", "--git-path", "FETCH_HEAD"]);
    let rel = rel.trim();
    if rel.is_empty() {
        return None;
    }
    let path = if std::path::Path::new(rel).is_absolute() {
        std::path::PathBuf::from(rel)
    } else {
        std::path::Path::new(root).join(rel)
    };
    std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()
        .map(|d| d.as_secs())
}

/// Whole-repo git health vs origin/main (best-effort; zeros on failure).
pub fn repo_health(root: &str) -> RepoHealth {
    let branch = git(&["-C", root, "rev-parse", "--abbrev-ref", "HEAD"])
        .trim()
        .to_string();
    let (ahead, behind) = parse_ahead_behind(&git(&[
        "-C",
        root,
        "rev-list",
        "--left-right",
        "--count",
        "HEAD...origin/main",
    ]));
    let stash = git(&["-C", root, "stash", "list"]).lines().count() as u32;
    let dirty = git(&["-C", root, "status", "--porcelain"]).lines().count() as u32;
    RepoHealth {
        branch,
        ahead,
        behind,
        stash,
        dirty,
        last_fetch_secs: fetch_head_age(root),
    }
}

/// Sort key matching the Python `rank()`: (bucket, tiebreak).
/// bucket 0 = ahead (most ahead first), 1 = dirty (most dirty first), 2 = clean.
pub fn rank(r: &Worktree) -> (u8, i64) {
    if r.ahead > 0 {
        (0, -(r.ahead as i64))
    } else if r.dirty > 0 {
        (1, -(r.dirty as i64))
    } else {
        (2, 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ahead_behind() {
        assert_eq!(parse_ahead_behind("3\t1"), (3, 1));
        assert_eq!(parse_ahead_behind("0\t0"), (0, 0));
        assert_eq!(parse_ahead_behind(""), (0, 0));
    }

    #[test]
    fn parses_insertions_and_deletions() {
        let s = " 3 files changed, 12 insertions(+), 4 deletions(-)";
        assert_eq!(parse_shortstat(s), (12, 4));
    }

    #[test]
    fn handles_missing_sides_and_empty() {
        assert_eq!(parse_shortstat(" 1 file changed, 5 insertions(+)"), (5, 0));
        assert_eq!(parse_shortstat(" 1 file changed, 2 deletions(-)"), (0, 2));
        assert_eq!(parse_shortstat(""), (0, 0));
    }

    fn wt(ahead: u32, dirty: u32) -> Worktree {
        Worktree {
            name: "x".into(),
            path: String::new(),
            branch: String::new(),
            ahead,
            dirty,
            ..Default::default()
        }
    }

    #[test]
    fn porcelain_paths() {
        assert_eq!(porcelain_path(" M src/main.rs"), Some("src/main.rs"));
        assert_eq!(porcelain_path("?? new dir/"), Some("new dir/"));
        assert_eq!(porcelain_path("R  old.rs -> new.rs"), Some("new.rs"));
        assert_eq!(porcelain_path("?? \"sp ace.txt\""), Some("sp ace.txt"));
        assert_eq!(porcelain_path("M"), None);
    }

    #[test]
    fn stage_order_puts_attention_first_and_dead_last() {
        let mut v = [
            Stage::Merged,
            Stage::Parked,
            Stage::Working,
            Stage::Stale,
            Stage::NeedsYou,
        ];
        v.sort();
        assert_eq!(v[0], Stage::NeedsYou);
        assert_eq!(v[1], Stage::Working);
        assert!(v[3].is_dead() && v[4].is_dead() && !v[2].is_dead());
    }

    #[test]
    fn ranks_ahead_then_dirty_then_clean() {
        let mut v = [wt(0, 0), wt(0, 3), wt(2, 0), wt(5, 0)];
        v.sort_by_key(rank);
        let order: Vec<(u32, u32)> = v.iter().map(|w| (w.ahead, w.dirty)).collect();
        assert_eq!(order, vec![(5, 0), (2, 0), (0, 3), (0, 0)]);
    }
}
