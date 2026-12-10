//! The Overview: agents, worktrees and open PRs merged into one list.
//!
//! Nothing is left out: every agent gets its own row (even when several share a
//! worktree), every worktree nobody is on gets a row, and so does every open PR
//! that has no worktree. Rows are grouped by what they need from you.

use super::git::{RowKind, Stage, Worktree};
use super::jobs::{AgentStage, Job, JobKind, Tool};
use super::prs::{OpenPr, Pr, PrState};
use crate::util::model_label;

/// The groups, in the order they're shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lane {
    NeedsYou,
    Ready,
    Working,
    PrOpen,
    Review,
    Unattended,
    Finished,
}

impl Lane {
    pub fn label(self) -> &'static str {
        match self {
            Lane::NeedsYou => "Needs you",
            Lane::Ready => "Ready to merge",
            Lane::Working => "Working",
            Lane::PrOpen => "PR open, not ready",
            Lane::Review => "To review",
            Lane::Unattended => "Unattended",
            Lane::Finished => "Finished",
        }
    }
    /// What the group means, shown beside its name.
    pub fn hint(self) -> &'static str {
        match self {
            Lane::NeedsYou => "an agent is waiting on your answer",
            Lane::Ready => "checks passed, merge when you like",
            Lane::Working => "agents busy now",
            Lane::PrOpen => "checks, conflicts or review outstanding",
            Lane::Review => "agent stopped and left work behind",
            Lane::Unattended => "unmerged work with nobody on it",
            Lane::Finished => "done or merged",
        }
    }
}

/// What the Stage column says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStage {
    Agent(AgentStage),
    Tree(Stage),
    /// An open PR with no checkout on this machine.
    PrOnly,
}

impl RowStage {
    pub fn label(self) -> &'static str {
        match self {
            RowStage::Agent(s) => s.label(),
            RowStage::Tree(s) => s.label(),
            RowStage::PrOnly => "open",
        }
    }
}

/// One line of the Overview.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub lane: Lane,
    pub stage: RowStage,
    /// Index into the jobs list, when an agent is on this row.
    pub job: Option<usize>,
    /// Index into the worktrees list, when it has a checkout.
    pub wt: Option<usize>,
    pub tool: Option<Tool>,
    /// Empty when nobody is on it.
    pub agent: String,
    /// Worktree folder, `main`, `↗ folder`; empty for a PR with no checkout.
    pub worktree: String,
    /// The worktree has since been removed.
    pub gone: bool,
    pub branch: String,
    /// The branch's open PR.
    pub pr: Option<Pr>,
    /// A PR the agent linked that isn't open on this branch (merged, closed, or
    /// in another repo).
    pub linked_pr: Option<String>,
    /// Which tool made the worktree.
    pub created_in: String,
    pub model: String,
    /// `(commits ahead, files uncommitted)`; `None` where git isn't counted.
    pub changes: Option<(u32, u32)>,
    pub active: Option<i64>,
}

/// The worktree row an agent belongs to.
fn worktree_of(j: &Job, wts: &[Worktree]) -> Option<usize> {
    let same = |a: &str, b: &str| a.trim_end_matches('/') == b.trim_end_matches('/');
    j.worktree_path
        .as_deref()
        .filter(|_| !j.worktree_gone)
        .and_then(|p| wts.iter().position(|w| same(&w.path, p)))
        // The `main` and `↗ elsewhere` rows are matched by their label.
        .or_else(|| {
            wts.iter()
                .position(|w| w.kind != RowKind::Worktree && w.name == j.place)
        })
}

fn pr_lane(pr: &Pr) -> Lane {
    if pr.state == PrState::Ready {
        Lane::Ready
    } else {
        Lane::PrOpen
    }
}

/// Merge the three lists. `jobs` must be in `link`'s order (most pressing
/// first): the first agent found on a worktree speaks for its PR and state.
pub fn build(jobs: &[Job], wts: &[Worktree], open: &[OpenPr]) -> Vec<Item> {
    let mut items = Vec::new();
    let mut claimed_wts = vec![false; wts.len()];
    let mut shown_prs: Vec<u64> = wts
        .iter()
        .filter_map(|w| w.pr.as_ref().map(|p| p.number))
        .collect();

    for (ji, j) in jobs.iter().enumerate() {
        if j.kind == JobKind::Orphan {
            continue; // the worktree gets its own row below
        }
        let wi = worktree_of(j, wts);
        let wt = wi.map(|i| &wts[i]);
        let primary = wi.is_some_and(|i| !std::mem::replace(&mut claimed_wts[i], true));
        let branch = wt
            .map(|w| w.branch.clone())
            .filter(|b| !b.is_empty())
            .or_else(|| j.worktree_branch.clone())
            .unwrap_or_else(|| {
                if j.place == "main" {
                    "main".to_string()
                } else {
                    String::new()
                }
            });
        let mut pr = wt.filter(|_| primary).and_then(|w| w.pr.clone());
        // The worktree is gone but its PR is still open: it belongs here.
        if wt.is_none() && !branch.is_empty() && branch != "main" {
            if let Some(p) = open
                .iter()
                .find(|p| p.branch == branch && !shown_prs.contains(&p.number))
            {
                shown_prs.push(p.number);
                pr = Some(Pr {
                    number: p.number,
                    state: p.state,
                });
            }
        }
        let stage = j.stage();
        let tree = wt
            .filter(|w| primary && w.kind == RowKind::Worktree)
            .map(|w| w.stage);
        let over = matches!(stage, AgentStage::Done | AgentStage::Stopped);
        let lane = match stage {
            AgentStage::NeedsYou => Lane::NeedsYou,
            AgentStage::Working => Lane::Working,
            _ => match (&pr, stage, tree) {
                (Some(p), _, _) => pr_lane(p),
                (None, _, Some(Stage::Merged | Stage::Empty)) => Lane::Finished,
                (None, AgentStage::Idle | AgentStage::Failed, _) => Lane::Review,
                (None, _, Some(Stage::Review)) => Lane::Review,
                (None, _, Some(Stage::Parked | Stage::Stale)) => Lane::Unattended,
                _ => Lane::Finished,
            },
        };
        // A finished agent's row says what became of its work.
        let shown_stage = match tree {
            Some(t @ (Stage::Review | Stage::Parked | Stage::Stale | Stage::Merged)) if over => {
                RowStage::Tree(t)
            }
            _ => RowStage::Agent(stage),
        };
        items.push(Item {
            lane,
            stage: shown_stage,
            job: Some(ji),
            wt: wi,
            tool: Some(j.tool),
            agent: j.name.clone(),
            worktree: wt
                .map(|w| w.name.clone())
                .unwrap_or_else(|| j.place.clone()),
            gone: wt.is_none() && j.worktree_gone,
            branch,
            linked_pr: pr
                .is_none()
                .then(|| j.prs.last().map(|n| format!("#{n}")))
                .flatten(),
            pr,
            created_in: wt.map(|w| w.created_in.clone()).unwrap_or_default(),
            model: model_label(&j.model),
            changes: wt
                .filter(|w| w.kind == RowKind::Worktree)
                .map(|w| (w.ahead, w.dirty)),
            active: j.updated_at,
        });
    }

    // Worktrees nobody is on.
    for (wi, w) in wts.iter().enumerate() {
        if claimed_wts[wi] {
            continue;
        }
        let lane = match (&w.pr, w.stage) {
            (Some(p), _) => pr_lane(p),
            (None, Stage::NeedsYou) => Lane::NeedsYou,
            (None, Stage::Working) => Lane::Working,
            (None, Stage::Review) => Lane::Review,
            (None, Stage::Parked | Stage::Stale) => Lane::Unattended,
            (None, Stage::Merged | Stage::Empty) => Lane::Finished,
        };
        items.push(Item {
            lane,
            stage: RowStage::Tree(w.stage),
            job: None,
            wt: Some(wi),
            tool: None,
            agent: String::new(),
            worktree: w.name.clone(),
            gone: false,
            branch: w.branch.clone(),
            pr: w.pr.clone(),
            linked_pr: None,
            created_in: w.created_in.clone(),
            model: String::new(),
            changes: (w.kind == RowKind::Worktree).then_some((w.ahead, w.dirty)),
            active: w.last_active,
        });
    }

    // Open PRs with no checkout and no agent.
    for p in open.iter().filter(|p| !shown_prs.contains(&p.number)) {
        let pr = Pr {
            number: p.number,
            state: p.state,
        };
        items.push(Item {
            lane: pr_lane(&pr),
            stage: RowStage::PrOnly,
            job: None,
            wt: None,
            tool: None,
            agent: String::new(),
            worktree: String::new(),
            gone: false,
            branch: p.branch.clone(),
            pr: Some(pr),
            linked_pr: None,
            created_in: String::new(),
            model: String::new(),
            changes: None,
            active: None,
        });
    }

    items.sort_by(|a, b| {
        a.lane.cmp(&b.lane).then_with(|| match a.lane {
            // Waiting longest first.
            Lane::NeedsYou => a.active.cmp(&b.active),
            // By name, so busy agents don't shuffle under your cursor.
            Lane::Working => a.agent.to_lowercase().cmp(&b.agent.to_lowercase()),
            _ => b.active.cmp(&a.active),
        })
    });
    items
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wt(name: &str, stage: Stage) -> Worktree {
        Worktree {
            name: name.into(),
            path: format!("/r/{name}"),
            branch: format!("feat/{name}"),
            stage,
            ..Worktree::default()
        }
    }

    fn job(name: &str, state: &str, wt: &str) -> Job {
        Job {
            name: name.into(),
            state: state.into(),
            worktree_path: Some(format!("/r/{wt}")),
            place: wt.into(),
            ..Job::default()
        }
    }

    fn open(number: u64, branch: &str, state: PrState) -> OpenPr {
        OpenPr {
            number,
            branch: branch.into(),
            head: String::new(),
            state,
        }
    }

    #[test]
    fn every_agent_worktree_and_open_pr_gets_a_row() {
        let mut ready = wt("ready", Stage::Review);
        ready.pr = Some(Pr {
            number: 7,
            state: PrState::Ready,
        });
        let wts = [
            wt("shared", Stage::Working),
            ready,
            wt("idle-tree", Stage::Stale),
            wt("landed", Stage::Merged),
        ];
        let jobs = [
            job("Asker", "blocked", "shared"),
            job("Helper", "working", "shared"),
            job("Finisher", "done", "ready"),
        ];
        let prs = [
            open(7, "feat/ready", PrState::Ready),
            open(9, "feat/elsewhere", PrState::Failing),
        ];
        let got: Vec<(Lane, String, String)> = build(&jobs, &wts, &prs)
            .into_iter()
            .map(|i| (i.lane, i.agent, i.branch))
            .collect();
        let row = |l, a: &str, b: &str| (l, a.to_string(), b.to_string());
        assert_eq!(
            got,
            vec![
                row(Lane::NeedsYou, "Asker", "feat/shared"),
                row(Lane::Ready, "Finisher", "feat/ready"),
                row(Lane::Working, "Helper", "feat/shared"),
                row(Lane::PrOpen, "", "feat/elsewhere"),
                row(Lane::Unattended, "", "feat/idle-tree"),
                row(Lane::Finished, "", "feat/landed"),
            ]
        );
    }

    #[test]
    fn a_finished_agent_shows_what_became_of_its_work() {
        let wts = [wt("a", Stage::Review), wt("b", Stage::Merged)];
        let jobs = [job("Left", "done", "a"), job("Shipped", "done", "b")];
        let items = build(&jobs, &wts, &[]);
        assert_eq!(items[0].lane, Lane::Review);
        assert_eq!(items[0].stage.label(), "review");
        assert_eq!(items[1].lane, Lane::Finished);
        assert_eq!(items[1].stage.label(), "merged");
    }

    #[test]
    fn a_removed_worktree_keeps_its_open_pr_on_the_agents_row() {
        let mut j = job("Ghost", "done", "removed");
        j.worktree_gone = true;
        j.worktree_branch = Some("feat/removed".into());
        let items = build(&[j], &[], &[open(3, "feat/removed", PrState::Ready)]);
        assert_eq!(items.len(), 1, "the PR isn't listed twice");
        assert_eq!(items[0].lane, Lane::Ready);
        assert!(items[0].gone);
    }

    #[test]
    fn agents_in_the_main_checkout_find_the_main_row() {
        let main = Worktree {
            kind: RowKind::Main,
            name: "main".into(),
            branch: "main".into(),
            stage: Stage::Working,
            ..Worktree::default()
        };
        let mut a = job("One", "working", "x");
        let mut b = job("Two", "done", "x");
        for j in [&mut a, &mut b] {
            j.worktree_path = None;
            j.place = "main".into();
        }
        let items = build(&[a, b], &[main], &[]);
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|i| i.branch == "main" && i.wt == Some(0)));
    }
}
