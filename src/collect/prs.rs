//! Open pull requests, via the GitHub CLI (`gh pr list`), matched to worktrees.
//!
//! This answers "is that branch finished and waiting to be merged?". It's
//! read-only and best-effort: no `gh`, not signed in, offline or not a GitHub
//! repo all just mean no PR column.

use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::git::{git, RowKind, Worktree};

/// How often GitHub is asked.
const TTL: Duration = Duration::from_secs(60);

/// Where an open PR stands, from "merge it" to the reason you can't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    /// Checks passed, no conflicts, nothing outstanding: waiting to be merged.
    Ready,
    /// The worktree has commits or edits the PR doesn't include yet.
    Unpushed,
    /// Checks are still running.
    Running,
    Failing,
    Conflicts,
    ChangesRequested,
    /// A required review hasn't happened.
    NeedsReview,
    Draft,
}

impl PrState {
    pub fn label(self) -> &'static str {
        match self {
            PrState::Ready => "ready",
            PrState::Unpushed => "unpushed",
            PrState::Running => "checks",
            PrState::Failing => "failing",
            PrState::Conflicts => "conflicts",
            PrState::ChangesRequested => "changes",
            PrState::NeedsReview => "review",
            PrState::Draft => "draft",
        }
    }
}

/// The open PR for a worktree's branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pr {
    pub number: u64,
    pub state: PrState,
}

/// One open PR as GitHub reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPr {
    pub number: u64,
    pub branch: String,
    /// Commit at the PR's head.
    pub head: String,
    pub state: PrState,
}

fn str_at<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// `(any check failed, any check still running)`. Entries are either check
/// runs (`status` + `conclusion`) or commit statuses (`state`).
fn checks(rollup: Option<&Value>) -> (bool, bool) {
    let (mut failed, mut running) = (false, false);
    for c in rollup.and_then(Value::as_array).into_iter().flatten() {
        let status = str_at(c, "status");
        if !status.is_empty() && status != "COMPLETED" {
            running = true;
            continue;
        }
        let result = match str_at(c, "conclusion") {
            "" => str_at(c, "state"),
            r => r,
        };
        match result {
            "FAILURE" | "ERROR" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED"
            | "STARTUP_FAILURE" => failed = true,
            "PENDING" | "EXPECTED" => running = true,
            _ => {}
        }
    }
    (failed, running)
}

/// Parse `gh pr list --json …`. PRs from forks are skipped: their branch names
/// say nothing about your local branches.
pub fn parse(json: &str) -> Vec<OpenPr> {
    let Ok(Value::Array(prs)) = serde_json::from_str(json) else {
        return Vec::new();
    };
    prs.iter()
        .filter(|p| p.get("isCrossRepository") != Some(&Value::Bool(true)))
        .filter_map(|p| {
            let (failed, running) = checks(p.get("statusCheckRollup"));
            let review = str_at(p, "reviewDecision");
            let state = if p.get("isDraft") == Some(&Value::Bool(true)) {
                PrState::Draft
            } else if str_at(p, "mergeable") == "CONFLICTING" {
                PrState::Conflicts
            } else if failed {
                PrState::Failing
            } else if review == "CHANGES_REQUESTED" {
                PrState::ChangesRequested
            } else if running {
                PrState::Running
            } else if review == "REVIEW_REQUIRED" {
                PrState::NeedsReview
            } else {
                PrState::Ready
            };
            Some(OpenPr {
                number: p.get("number")?.as_u64()?,
                branch: str_at(p, "headRefName").to_string(),
                head: str_at(p, "headRefOid").to_string(),
                state,
            })
        })
        .collect()
}

/// The repo's open PRs, asking GitHub at most once a minute. A failed request
/// keeps the last answer, so a network blip doesn't blank the column.
pub fn open_prs(root: &str) -> Vec<OpenPr> {
    type Cached = Option<(Instant, String, Vec<OpenPr>)>;
    static CACHE: Mutex<Cached> = Mutex::new(None);
    let Ok(mut cache) = CACHE.lock() else {
        return Vec::new();
    };
    let last = match cache.as_ref() {
        Some((at, r, prs)) if r == root => {
            if at.elapsed() < TTL {
                return prs.clone();
            }
            prs.clone()
        }
        _ => Vec::new(),
    };
    let fresh = Command::new("gh")
        .args(["pr", "list", "--state", "open", "--limit", "100", "--json"])
        .arg("number,headRefName,headRefOid,isDraft,mergeable,reviewDecision,isCrossRepository,statusCheckRollup")
        .current_dir(root)
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse(&String::from_utf8_lossy(&o.stdout)));
    let prs = fresh.unwrap_or(last);
    *cache = Some((Instant::now(), root.to_string(), prs.clone()));
    prs
}

/// Give each worktree its branch's open PR. `ahead_of(path, commit)` says
/// whether the worktree has commits beyond the PR's head.
pub fn attach(wts: &mut [Worktree], prs: &[OpenPr], ahead_of: impl Fn(&str, &str) -> bool) {
    for w in wts.iter_mut() {
        w.pr = None;
        if w.kind != RowKind::Worktree {
            continue;
        }
        let Some(p) = prs.iter().find(|p| p.branch == w.branch) else {
            continue;
        };
        // "Ready" is only true if the PR holds everything in the worktree.
        let unpushed = p.state != PrState::Draft && (w.dirty > 0 || ahead_of(&w.path, &p.head));
        w.pr = Some(Pr {
            number: p.number,
            state: if unpushed { PrState::Unpushed } else { p.state },
        });
    }
}

/// Whether the checkout at `path` has commits that `commit` doesn't. False if
/// `commit` isn't known locally (someone else pushed; nothing of ours is missing).
pub fn has_commits_beyond(path: &str, commit: &str) -> bool {
    git(&[
        "-C",
        path,
        "rev-list",
        "--count",
        &format!("{commit}..HEAD"),
    ])
    .trim()
    .parse::<u32>()
    .is_ok_and(|n| n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(extra: &str) -> PrState {
        let json = format!(r#"[{{"number":1,"headRefName":"b","headRefOid":"abc"{extra}}}]"#);
        parse(&json)[0].state
    }

    #[test]
    fn classifies_what_stands_between_a_pr_and_merging() {
        let ok = r#"{"status":"COMPLETED","conclusion":"SUCCESS"}"#;
        let skip = r#"{"status":"COMPLETED","conclusion":"NEUTRAL"}"#;
        let bad = r#"{"status":"COMPLETED","conclusion":"FAILURE"}"#;
        let busy = r#"{"status":"IN_PROGRESS","conclusion":""}"#;
        let with = |c: &[&str]| pr(&format!(r#","statusCheckRollup":[{}]"#, c.join(",")));
        assert_eq!(with(&[ok, skip]), PrState::Ready);
        assert_eq!(with(&[ok, busy]), PrState::Running);
        assert_eq!(with(&[busy, bad]), PrState::Failing);
        assert_eq!(with(&[r#"{"state":"PENDING"}"#]), PrState::Running);
        assert_eq!(pr(""), PrState::Ready, "no checks configured");
        assert_eq!(pr(r#","isDraft":true"#), PrState::Draft);
        assert_eq!(pr(r#","mergeable":"CONFLICTING""#), PrState::Conflicts);
        assert_eq!(
            pr(r#","reviewDecision":"CHANGES_REQUESTED""#),
            PrState::ChangesRequested
        );
        assert_eq!(
            pr(r#","reviewDecision":"REVIEW_REQUIRED""#),
            PrState::NeedsReview
        );
    }

    #[test]
    fn ignores_forks_and_bad_output() {
        assert!(
            parse(r#"[{"number":1,"headRefName":"main","isCrossRepository":true}]"#).is_empty()
        );
        assert!(parse("gh: not logged in").is_empty());
    }

    #[test]
    fn matches_by_branch_and_flags_work_the_pr_is_missing() {
        let open = parse(
            r#"[{"number":7,"headRefName":"feat/a","headRefOid":"abc"},
                {"number":8,"headRefName":"feat/b","headRefOid":"def"},
                {"number":9,"headRefName":"feat/c","headRefOid":"ghi"}]"#,
        );
        let wt = |branch: &str, dirty| Worktree {
            branch: branch.into(),
            path: branch.into(),
            dirty,
            ..Worktree::default()
        };
        let mut wts = vec![
            wt("feat/a", 0),
            wt("feat/b", 2),
            wt("feat/c", 0),
            wt("x", 0),
        ];
        attach(&mut wts, &open, |path, _| path == "feat/c");
        let got: Vec<_> = wts
            .iter()
            .map(|w| w.pr.as_ref().map(|p| (p.number, p.state)))
            .collect();
        assert_eq!(
            got,
            vec![
                Some((7, PrState::Ready)),
                Some((8, PrState::Unpushed)),
                Some((9, PrState::Unpushed)),
                None
            ]
        );
    }
}
