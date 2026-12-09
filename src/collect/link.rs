//! Join agents to worktrees — the pure core of the Jobs and Worktrees widgets.
//!
//! Takes the raw agents (`~/.claude/jobs`), the live sessions the CLI reports,
//! and the worktrees git knows about, and answers the two questions the
//! dashboard exists for: *which agent is on which worktree*, and *what stage is
//! each worktree at* (someone working on it, waiting on you, ready for review,
//! or dead). No IO here, so every rule below is unit-tested.

use crate::collect::agents::LiveSession;
use crate::collect::git::{AgentRef, RowKind, Stage, Worktree};
use crate::collect::jobs::{rank_job, AgentStage, Job, JobKind, Tool};
use crate::util::worktree_label;

/// Settings that shape the join (derived from `Config` in `refresh.rs`).
#[derive(Debug, Clone)]
pub struct LinkCfg {
    /// The repo's top-level directory (the main checkout).
    pub root: String,
    /// Drop background agents that belong to other repositories.
    pub repo_only: bool,
    /// List interactive sessions running inside this repo.
    pub interactive: bool,
    /// Add a "no agent" Jobs row for each unowned worktree.
    pub orphan_rows: bool,
    /// Drop finished agents this long after their last update.
    pub hide_finished_secs: Option<i64>,
    /// Unmerged, agent-less worktrees untouched for this long are "stale".
    pub stale_secs: i64,
}

impl Default for LinkCfg {
    fn default() -> Self {
        LinkCfg {
            root: String::new(),
            repo_only: false,
            interactive: true,
            orphan_rows: true,
            hide_finished_secs: None,
            stale_secs: 3 * 86_400,
        }
    }
}

fn norm_path(p: &str) -> &str {
    p.trim_end_matches('/')
}

/// Is `path` the directory `dir` or somewhere inside it?
fn within(path: &str, dir: &str) -> bool {
    let (p, d) = (norm_path(path), norm_path(dir));
    !d.is_empty() && (p == d || p.strip_prefix(d).is_some_and(|rest| rest.starts_with('/')))
}

/// Claude Code names a session's transcript directory after its working
/// directory with every non-alphanumeric character replaced by `-`
/// (`/r/.claude/worktrees/x` -> `-r--claude-worktrees-x`).
pub fn encode_project_dir(path: &str) -> String {
    norm_path(path)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Lowercased alphanumerics only — so "RemoteLogging" and "remote-logging-mcp"
/// can be compared by containment.
fn norm_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

/// Index of the worktree containing `path` (the deepest one, if nested).
fn worktree_containing(wts: &[Worktree], path: &str) -> Option<usize> {
    wts.iter()
        .enumerate()
        .filter(|(_, w)| within(path, &w.path))
        .max_by_key(|(_, w)| norm_path(&w.path).len())
        .map(|(i, _)| i)
}

/// Which tool made a worktree, judged from where it lives: each tool creates
/// its worktrees in its own place. Falls back to the tool of the earliest agent
/// that worked there; empty when neither says (e.g. made by hand with `git`).
fn created_in(path: &str, owners: &[&Job]) -> String {
    let p = format!("{}/", norm_path(path));
    let by_place = [
        ("/.claude/worktrees/", "Claude Code"),
        ("/.codex/worktrees/", "Codex"),
        ("/.grok/worktrees/", "Grok Build"),
        ("/.cursor/worktrees/", "Cursor"),
    ];
    if let Some((_, tool)) = by_place.iter().find(|(dir, _)| p.contains(dir)) {
        return tool.to_string();
    }
    owners
        .iter()
        .filter(|j| j.kind != JobKind::Orphan)
        .min_by_key(|j| j.created_at.unwrap_or(i64::MAX))
        .map(|j| j.tool.label().to_string())
        .unwrap_or_default()
}

/// How many of an agent's most recent touched paths are weighed.
const TOUCH_WINDOW: usize = 40;

/// Where an agent's recent tool calls say it is working.
#[derive(Debug, PartialEq)]
enum Touch {
    /// One of this repo's worktrees (index into `wts`).
    Worktree(usize),
    /// The repo's main checkout.
    Main,
    /// A checkout outside this repo.
    Elsewhere(String),
}

/// The place most of an agent's recent touched paths are in (ties go to the
/// one touched last). `touched` holds checkout roots or plain paths.
fn place_by_touch(wts: &[Worktree], root: &str, touched: &[String]) -> Option<Touch> {
    let recent = &touched[touched.len().saturating_sub(TOUCH_WINDOW)..];
    // (key, hits, last index)
    let mut score: Vec<(String, usize, usize)> = Vec::new();
    for (k, p) in recent.iter().enumerate() {
        let key = match worktree_containing(wts, p) {
            Some(i) => format!("w:{i}"),
            None if within(p, root) => "main".to_string(),
            None => format!("e:{p}"),
        };
        match score.iter_mut().find(|s| s.0 == key) {
            Some(s) => {
                s.1 += 1;
                s.2 = k + 1;
            }
            None => score.push((key, 1, k + 1)),
        }
    }
    let (key, _, _) = score.into_iter().max_by_key(|s| (s.1, s.2))?;
    Some(if let Some(i) = key.strip_prefix("w:") {
        Touch::Worktree(i.parse().ok()?)
    } else if let Some(p) = key.strip_prefix("e:") {
        Touch::Elsewhere(p.to_string())
    } else {
        Touch::Main
    })
}

fn owns(j: &Job, w: &Worktree) -> bool {
    j.worktree_path.as_deref().map(norm_path) == Some(norm_path(&w.path))
}

/// Classify a worktree. `w.agents` and `w.last_active` must already be set.
fn stage_of(w: &Worktree, stale_secs: i64, now: i64) -> Stage {
    let has = |s: AgentStage| w.agents.iter().any(|a| a.stage == s);
    if has(AgentStage::NeedsYou) {
        return Stage::NeedsYou;
    }
    if has(AgentStage::Working) {
        return Stage::Working;
    }
    // Nothing uncommitted and nothing the base branch lacks: this worktree is
    // dead weight whether or not a finished agent is still attached to it.
    if w.dirty == 0 && w.landed {
        return if w.ahead == 0 {
            Stage::Empty
        } else {
            Stage::Merged
        };
    }
    if w.last_active.is_some_and(|t| now - t > stale_secs) {
        return Stage::Stale;
    }
    if w.agents.is_empty() {
        Stage::Parked
    } else {
        Stage::Review
    }
}

/// Rows for the main checkout and for outside checkouts that unfinished agents
/// are working in (see step 5b of [`link`]).
fn extra_rows(
    jobs: &[Job],
    cfg: &LinkCfg,
    now: i64,
    in_repo: &dyn Fn(&str) -> bool,
) -> Vec<Worktree> {
    let mut groups: Vec<(RowKind, String, Vec<&Job>)> = Vec::new();
    for j in jobs.iter().filter(|j| {
        j.worktree_path.is_none() && j.kind != JobKind::Orphan && !j.stage().is_finished()
    }) {
        let (kind, path) = match &j.elsewhere {
            Some(dir) => (RowKind::External, dir.clone()),
            None if in_repo(&j.cwd) || in_repo(&j.origin_cwd) => (RowKind::Main, cfg.root.clone()),
            None => continue,
        };
        match groups.iter_mut().find(|g| g.0 == kind && g.1 == path) {
            Some(g) => g.2.push(j),
            None => groups.push((kind, path, vec![j])),
        }
    }
    groups
        .into_iter()
        .map(|(kind, path, mut mine)| {
            mine.sort_by_key(|j| rank_job(j));
            let folder = std::path::Path::new(&path)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            let mut w = Worktree {
                kind,
                name: match kind {
                    RowKind::Main => "main".to_string(),
                    _ => format!("↗ {folder}"),
                },
                branch: match kind {
                    RowKind::Main => "main".to_string(),
                    _ => String::new(),
                },
                created_in: match kind {
                    // The repo itself wasn't made by an agent tool.
                    RowKind::Main => String::new(),
                    _ => created_in(&path, &mine),
                },
                path,
                agents: mine
                    .iter()
                    .map(|j| AgentRef {
                        name: j.name.clone(),
                        stage: j.stage(),
                    })
                    .collect(),
                last_active: mine.iter().filter_map(|j| j.updated_at).max(),
                ..Default::default()
            };
            // Git counts aren't gathered for these rows, so the stage comes
            // from the agents alone (never "merged"/"empty").
            w.stage = stage_of(&w, cfg.stale_secs, now).min(Stage::Parked);
            if w.stage == Stage::Parked {
                w.stage = Stage::Review; // an idle agent sits here
            }
            w
        })
        .collect()
}

/// Turn an interactive CLI session into a Jobs row.
fn interactive_job(l: &LiveSession, now: i64) -> Job {
    let busy = l.status.as_deref() == Some("busy");
    let state = match l.status.as_deref() {
        Some("busy") => "working",
        Some("waiting") => "blocked",
        _ => "idle",
    };
    let key = l
        .session_id
        .clone()
        .or_else(|| l.pid.map(|p| p.to_string()))
        .unwrap_or_default();
    Job {
        id: format!("session:{key}"),
        name: l.name.clone().unwrap_or_else(|| "session".to_string()),
        state: state.to_string(),
        kind: JobKind::Interactive,
        cwd: l.cwd.clone(),
        origin_cwd: l.cwd.clone(),
        created_at: l.started_at,
        // The CLI doesn't report a last-activity time; a busy session is active now.
        updated_at: busy.then_some(now),
        detail: "interactive session".to_string(),
        live_cwd: Some(l.cwd.clone()),
        live_status: l.status.clone(),
        waiting_for: l.waiting_for.clone(),
        model: l.model.clone().unwrap_or_default(),
        session_id: l.session_id.clone().unwrap_or_default(),
        ..Default::default()
    }
}

/// Join agents and worktrees.
///
/// Returns the Jobs rows (sorted: needs-you first, finished last, orphan rows
/// at the end) and the worktrees annotated with their agents, stage and
/// last-active time (sorted by stage, most recently active first).
pub fn link(
    mut jobs: Vec<Job>,
    live: &[LiveSession],
    mut wts: Vec<Worktree>,
    cfg: &LinkCfg,
    now: i64,
) -> (Vec<Job>, Vec<Worktree>) {
    // Rows this function added on an earlier pass (the fast refresh re-joins
    // against the last published list) are rebuilt below, never fed back in.
    wts.retain(|w| w.kind == RowKind::Worktree);
    // The repo's own checkout plus every worktree (which may live outside it).
    let repo_dirs: Vec<String> = std::iter::once(cfg.root.clone())
        .chain(wts.iter().map(|w| w.path.clone()))
        .collect();
    let in_repo = |p: &str| repo_dirs.iter().any(|d| within(p, d));

    // 1. Overlay live process status onto the background jobs it belongs to.
    for j in &mut jobs {
        if let Some(l) = live.iter().find(|l| l.id.as_deref() == Some(j.id.as_str())) {
            j.live_status = l.status.clone();
            j.waiting_for = l.waiting_for.clone();
            // Only a running process has a trustworthy cwd; an exited one
            // reports where it was launched.
            if l.pid.is_some() && !l.cwd.is_empty() {
                j.live_cwd = Some(l.cwd.clone());
            }
        }
    }

    // 2. Interactive sessions running inside this repo are agents too.
    if cfg.interactive {
        jobs.extend(
            live.iter()
                .filter(|l| l.kind == "interactive" && l.pid.is_some() && in_repo(&l.cwd))
                .map(|l| interactive_job(l, now)),
        );
    }

    // 3. Work out which worktree each agent is in. In order of trust:
    //    its recorded worktree, where its process is right now, then where its
    //    transcript says it has been running.
    for j in &mut jobs {
        // A recorded worktree is trusted unless it has since been deleted, in
        // which case the agent may well have moved on to another one.
        if j.worktree_path.is_some() && !j.worktree_gone {
            continue;
        }
        let by_cwd = j
            .live_cwd
            .as_deref()
            .and_then(|c| worktree_containing(&wts, c));
        let by_transcript = || {
            let dir = encode_project_dir(&j.session_dir);
            (!dir.is_empty())
                .then(|| wts.iter().position(|w| encode_project_dir(&w.path) == dir))
                .flatten()
        };
        // Codex and Grok sessions stay rooted where they started, even when the
        // agent made a worktree and works in it: go by the paths it touches.
        let touch = place_by_touch(&wts, &cfg.root, &j.touched);
        if let Some(Touch::Elsewhere(dir)) = &touch {
            j.elsewhere = Some(dir.clone());
        }
        let by_touch = || match touch {
            Some(Touch::Worktree(i)) => Some(i),
            _ => None,
        };
        if let Some(i) = by_cwd.or_else(by_touch).or_else(by_transcript) {
            j.worktree_path = Some(wts[i].path.clone());
            j.worktree_branch = Some(wts[i].branch.clone());
            j.worktree_gone = false;
        }
    }

    // 4. Last resort, by name: a worktree-less agent whose normalised name is
    //    contained in an unowned worktree's folder/branch name (agent
    //    `RemoteLogging` <-> worktree `remote-logging-mcp`). Only an
    //    **unambiguous** match links: one candidate agent for the worktree, and
    //    that agent matches no other unowned worktree.
    let unowned: Vec<usize> = (0..wts.len())
        .filter(|&i| !jobs.iter().any(|j| owns(j, &wts[i])))
        .collect();
    let name_match = |j: &Job, w: &Worktree| {
        // Codex thread names are auto-generated from the prompt, so they say
        // nothing about a worktree; its recorded cwd already placed it.
        if j.worktree_path.is_some() || j.kind != JobKind::Background || j.tool != Tool::Claude {
            return false;
        }
        // An agent known to live in some other repo can't be on our worktree.
        if !j.cwd.is_empty() && !in_repo(&j.cwd) {
            return false;
        }
        let jn = norm_name(&j.name);
        !jn.is_empty() && (norm_name(&w.name).contains(&jn) || norm_name(&w.branch).contains(&jn))
    };
    let mut attach: Vec<(usize, usize)> = Vec::new(); // (job, worktree)
    for &wi in &unowned {
        let candidates: Vec<usize> = (0..jobs.len())
            .filter(|&ji| name_match(&jobs[ji], &wts[wi]))
            .collect();
        if let [ji] = candidates.as_slice() {
            let elsewhere = unowned
                .iter()
                .any(|&oi| oi != wi && name_match(&jobs[*ji], &wts[oi]));
            if !elsewhere {
                attach.push((*ji, wi));
            }
        }
    }
    for (ji, wi) in attach {
        jobs[ji].worktree_path = Some(wts[wi].path.clone());
        jobs[ji].worktree_branch = Some(wts[wi].branch.clone());
    }

    // 5. Annotate every worktree with its agents, last sign of life, and stage.
    //    This runs before any hiding so a worktree keeps its (finished) agent
    //    even when that agent is filtered out of the Jobs list.
    for w in &mut wts {
        // git is the authority on which branch a worktree has checked out; the
        // branch an agent recorded when it started may since have been renamed.
        for j in jobs.iter_mut().filter(|j| owns(j, w)) {
            j.worktree_branch = Some(w.branch.clone());
        }
        let mut mine: Vec<&Job> = jobs.iter().filter(|j| owns(j, w)).collect();
        w.created_in = created_in(&w.path, &mine);
        mine.sort_by_key(|j| rank_job(j));
        w.agents = mine
            .iter()
            .map(|j| AgentRef {
                name: j.name.clone(),
                stage: j.stage(),
            })
            .collect();
        let agent_ts = mine.iter().filter_map(|j| j.updated_at).max();
        w.last_active = [w.last_commit, w.last_change, agent_ts]
            .into_iter()
            .flatten()
            .max();
        w.stage = stage_of(w, cfg.stale_secs, now);
    }
    // 5b. Agents not on one of this repo's worktrees still get a row, so the
    //     Worktrees table shows every agent at work: one for the main checkout
    //     and one per outside checkout. Only unfinished agents make a row.
    wts.extend(extra_rows(&jobs, cfg, now, &in_repo));
    wts.sort_by_key(|w| (w.stage, -w.last_active.unwrap_or(0)));

    // 6. Scope and tidy the Jobs list.
    if cfg.repo_only {
        jobs.retain(|j| {
            j.kind != JobKind::Background
                || [Some(&j.cwd), Some(&j.origin_cwd), j.worktree_path.as_ref()]
                    .into_iter()
                    .flatten()
                    .any(|p| in_repo(p))
        });
    }
    if let Some(max_age) = cfg.hide_finished_secs {
        jobs.retain(|j| {
            !(j.stage().is_finished() && j.updated_at.is_some_and(|u| now - u > max_age))
        });
    }
    for j in &mut jobs {
        j.place = match (&j.worktree_path, &j.worktree_branch) {
            // Rooted here but working in another checkout: name that checkout.
            (None, _) if j.elsewhere.is_some() => {
                std::path::Path::new(j.elsewhere.as_deref().unwrap_or(""))
                    .file_name()
                    .map(|s| format!("↗ {}", s.to_string_lossy()))
                    .unwrap_or_else(|| "—".to_string())
            }
            (None, _) if in_repo(&j.cwd) || in_repo(&j.origin_cwd) => "main".to_string(),
            (None, _) => {
                // Another repo's agent. Its transcript directory still names the
                // worktree it runs in (`…--claude-worktrees-<name>`); failing
                // that, show the repo's folder so the column isn't blank.
                let dir = if j.origin_cwd.is_empty() {
                    &j.cwd
                } else {
                    &j.origin_cwd
                };
                match j.session_dir.rsplit_once("--claude-worktrees-") {
                    Some((_, name)) if !name.is_empty() => name.to_string(),
                    _ => std::path::Path::new(dir)
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "—".to_string()),
                }
            }
            (path, branch) => {
                let label = worktree_label(branch.as_deref(), path.as_deref());
                if j.worktree_gone {
                    format!("✗ {label}") // the worktree has been removed
                } else {
                    label
                }
            }
        };
    }
    jobs.sort_by_key(rank_job);

    // 7. Optionally stand in a "no agent" row for each worktree nobody is on.
    if cfg.orphan_rows {
        for w in wts.iter().filter(|w| w.agents.is_empty()) {
            jobs.push(Job {
                id: format!("worktree:{}", w.path),
                name: w.name.clone(),
                state: "no agent".into(),
                kind: JobKind::Orphan,
                cwd: w.path.clone(),
                worktree_path: Some(w.path.clone()),
                worktree_branch: Some(w.branch.clone()),
                updated_at: w.last_active,
                place: worktree_label(Some(&w.branch), Some(&w.path)),
                ..Default::default()
            });
        }
    }
    (jobs, wts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;
    const DAY: i64 = 86_400;

    fn wt(name: &str, branch: &str) -> Worktree {
        Worktree {
            name: name.into(),
            path: format!("/r/.claude/worktrees/{name}"),
            branch: branch.into(),
            ahead: 2,
            last_commit: Some(NOW - 600),
            ..Default::default()
        }
    }

    fn job(name: &str, state: &str) -> Job {
        Job {
            id: name.to_lowercase(),
            name: name.into(),
            state: state.into(),
            updated_at: Some(NOW - 60),
            ..Default::default()
        }
    }

    fn on(mut j: Job, worktree: &str) -> Job {
        j.worktree_path = Some(format!("/r/.claude/worktrees/{worktree}"));
        j
    }

    fn cfg() -> LinkCfg {
        LinkCfg {
            root: "/r".into(),
            ..Default::default()
        }
    }

    #[test]
    fn created_in_comes_from_where_the_worktree_lives_then_its_first_agent() {
        use crate::collect::jobs::Tool;
        let at = |path: &str| Worktree {
            name: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            ..wt("x", "b")
        };
        let wts = vec![
            at("/r/.claude/worktrees/claude-made"),
            at("/h/.codex/worktrees/ed94/r"),
            at("/h/.grok/worktrees/r/grok-made"),
            at("/h/.cursor/worktrees/r/cursor-made"),
            at("/r-elsewhere/by-hand"),
            at("/r-elsewhere/codex-session"),
        ];
        // Two agents worked in the hand-made one; the first to start decides.
        let mut later = job("Later", "working");
        later.worktree_path = Some("/r-elsewhere/codex-session".into());
        later.created_at = Some(NOW - 100);
        let mut first = job("First", "done");
        first.worktree_path = Some("/r-elsewhere/codex-session".into());
        first.created_at = Some(NOW - 9_000);
        first.tool = Tool::Codex;
        let (_, wts) = link(vec![later, first], &[], wts, &cfg(), NOW);
        let made = |name: &str| find(&wts, name).created_in.clone();
        assert_eq!(made("claude-made"), "Claude Code");
        assert_eq!(made("r"), "Codex");
        assert_eq!(made("grok-made"), "Grok Build");
        assert_eq!(made("cursor-made"), "Cursor");
        assert_eq!(made("codex-session"), "Codex");
        assert_eq!(made("by-hand"), "");
    }

    #[test]
    fn agent_rooted_in_main_is_placed_by_the_paths_it_touches() {
        let mut a = job("Supabase", "working");
        a.live_cwd = Some("/r".into()); // the main checkout, not a worktree
        a.touched = vec![
            "/r/.claude/worktrees/beta/notes.md".into(), // a glance elsewhere
            "/r/.claude/worktrees/alpha/src/lib.rs".into(),
            "/r/.claude/worktrees/alpha/src/main.rs".into(),
            "/tmp/scratch".into(),
        ];
        let mut idle = job("Reader", "idle");
        idle.live_cwd = Some("/r".into());
        idle.cwd = "/r".into();
        idle.touched = vec!["/r/README.md".into()];
        let (jobs, wts) = link(
            vec![a, idle],
            &[],
            vec![wt("alpha", "a"), wt("beta", "b")],
            &cfg(),
            NOW,
        );
        let a = jobs.iter().find(|j| j.name == "Supabase").unwrap();
        assert_eq!(a.place, "alpha");
        assert_eq!(find(&wts, "alpha").agents[0].name, "Supabase");
        assert!(find(&wts, "beta").agents.is_empty());
        // Only touched the main checkout: stays on main.
        assert_eq!(
            jobs.iter().find(|j| j.name == "Reader").unwrap().place,
            "main"
        );
    }

    #[test]
    fn recent_work_in_another_checkout_outvotes_older_worktree_hits() {
        let mut a = job("RaspberryPI", "working");
        a.live_cwd = Some("/r".into());
        a.cwd = "/r".into();
        a.touched = vec!["/r/.claude/worktrees/alpha".to_string(); 5];
        a.touched.extend(vec!["/other/pi-fix".to_string(); 8]);
        let (jobs, wts) = link(vec![a], &[], vec![wt("alpha", "a")], &cfg(), NOW);
        assert_eq!(jobs[0].place, "↗ pi-fix");
        assert!(jobs[0].worktree_path.is_none());
        assert!(find(&wts, "alpha").agents.is_empty());
        // Only the most recent TOUCH_WINDOW paths count.
        let mut b = job("Mover", "working");
        b.live_cwd = Some("/r".into());
        b.touched = vec!["/other/old".to_string(); 100];
        b.touched.extend(vec![
            "/r/.claude/worktrees/alpha".to_string();
            TOUCH_WINDOW / 2 + 1
        ]);
        let (jobs, _) = link(vec![b], &[], vec![wt("alpha", "a")], &cfg(), NOW);
        assert_eq!(jobs[0].place, "alpha");
    }

    #[test]
    fn agents_in_main_or_another_checkout_get_their_own_worktree_rows() {
        let mut ui = job("MyPersonalAIUI", "working");
        ui.cwd = "/r".into();
        ui.live_cwd = Some("/r".into());
        let mut pi = job("RaspberryPI", "working");
        pi.cwd = "/r".into();
        pi.live_cwd = Some("/r".into());
        pi.tool = crate::collect::jobs::Tool::Grok;
        pi.touched = vec!["/other/fix-pi".to_string(); 3];
        let mut on_wt = on(job("Supabase", "working"), "alpha");
        on_wt.cwd = "/r".into();
        // Finished agents in main don't make a row.
        let mut old = job("OddJobs", "done");
        old.cwd = "/r".into();
        let (_, wts) = link(
            vec![ui, pi, on_wt, old],
            &[],
            vec![wt("alpha", "a")],
            &cfg(),
            NOW,
        );
        let names: Vec<&str> = wts.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(wts.len(), 3, "{names:?}");
        let main = find(&wts, "main");
        assert_eq!(main.kind, RowKind::Main);
        assert_eq!(main.stage, Stage::Working);
        assert_eq!(main.agents.len(), 1);
        assert_eq!(main.agents[0].name, "MyPersonalAIUI");
        let ext = find(&wts, "↗ fix-pi");
        assert_eq!(ext.kind, RowKind::External);
        assert_eq!(ext.agents[0].name, "RaspberryPI");
        assert_eq!(ext.created_in, "Grok Build");
        assert_eq!(find(&wts, "alpha").agents[0].name, "Supabase");

        // The fast refresh re-joins against the list it published last time:
        // the extra rows must come back exactly once, not be fed back in.
        let mk = || {
            let mut ui = job("MyPersonalAIUI", "working");
            ui.cwd = "/r".into();
            let mut pi = job("RaspberryPI", "working");
            pi.cwd = "/r".into();
            pi.touched = vec!["/other/fix-pi".to_string(); 3];
            vec![ui, pi]
        };
        let (_, first) = link(mk(), &[], vec![wt("alpha", "a")], &cfg(), NOW);
        let (jobs, again) = link(mk(), &[], first.clone(), &cfg(), NOW);
        let names = |w: &[Worktree]| {
            let mut v: Vec<String> = w.iter().map(|w| w.name.clone()).collect();
            v.sort();
            v
        };
        assert_eq!(names(&again), names(&first));
        assert_eq!(names(&again), vec!["alpha", "main", "↗ fix-pi"]);
        let pi = jobs.iter().find(|j| j.name == "RaspberryPI").unwrap();
        assert!(pi.worktree_path.is_none());
        assert_eq!(pi.place, "↗ fix-pi");

        // Nobody working in main: no main row.
        let mut done = job("Done", "done");
        done.cwd = "/r".into();
        let (_, wts) = link(vec![done], &[], vec![], &cfg(), NOW);
        assert!(wts.is_empty());
    }

    fn find<'a>(wts: &'a [Worktree], name: &str) -> &'a Worktree {
        wts.iter().find(|w| w.name == name).unwrap()
    }

    #[test]
    fn appends_orphan_rows_only_for_unowned_worktrees() {
        let jobs = vec![on(job("Governour", "working"), "x")];
        let wts = vec![wt("x", "worktree-x"), wt("y", "feature/y")];
        let (jobs, _) = link(jobs, &[], wts, &cfg(), NOW);
        assert_eq!(jobs.len(), 2);
        let orphan = jobs.iter().find(|j| j.name == "y").unwrap();
        assert_eq!(orphan.stage(), AgentStage::NoAgent);
        assert_eq!(orphan.worktree_branch.as_deref(), Some("feature/y"));
        // The owned worktree is not duplicated as an orphan, and orphans sort last.
        assert_eq!(jobs.iter().filter(|j| j.name == "x").count(), 0);
        assert_eq!(jobs[0].name, "Governour");
        assert_eq!(jobs[0].place, "x");
    }

    #[test]
    fn git_branch_overrides_the_one_the_agent_recorded() {
        let mut j = on(job("A", "working"), "x");
        j.worktree_branch = Some("worktree-x".into()); // as launched
        let (jobs, _) = link(vec![j], &[], vec![wt("x", "feat/renamed")], &cfg(), NOW);
        assert_eq!(jobs[0].worktree_branch.as_deref(), Some("feat/renamed"));
    }

    #[test]
    fn orphan_rows_can_be_switched_off() {
        let c = LinkCfg {
            orphan_rows: false,
            ..cfg()
        };
        let (jobs, wts) = link(vec![], &[], vec![wt("y", "feature/y")], &c, NOW);
        assert!(jobs.is_empty());
        assert_eq!(wts.len(), 1); // the worktree itself is still listed
    }

    #[test]
    fn attributes_worktree_to_agent_by_name_when_unambiguous() {
        let jobs = vec![job("RemoteLogging", "blocked"), job("Dotfiles", "blocked")];
        let wts = vec![
            wt("remote-logging-mcp", "feature/logs"),
            wt("admin-backoffice", "feature/admin"),
        ];
        let (jobs, wts) = link(jobs, &[], wts, &cfg(), NOW);

        let rl = jobs.iter().find(|j| j.name == "RemoteLogging").unwrap();
        assert_eq!(
            rl.worktree_path.as_deref(),
            Some("/r/.claude/worktrees/remote-logging-mcp")
        );
        assert_eq!(rl.state, "blocked"); // keeps its real state
        assert!(!jobs.iter().any(|j| j.name == "remote-logging-mcp"));
        // The unmatched worktree still gets its 'no agent' row…
        let orphan = jobs.iter().find(|j| j.name == "admin-backoffice").unwrap();
        assert_eq!(orphan.stage(), AgentStage::NoAgent);
        // …and Dotfiles matched nothing and stays worktree-less.
        assert!(jobs
            .iter()
            .find(|j| j.name == "Dotfiles")
            .unwrap()
            .worktree_path
            .is_none());
        // The worktree now knows its agent and that it's waiting on you.
        let w = find(&wts, "remote-logging-mcp");
        assert_eq!(w.agents[0].name, "RemoteLogging");
        assert_eq!(w.stage, Stage::NeedsYou);
    }

    #[test]
    fn ambiguous_name_matches_link_nothing() {
        // "Memory" fits both memory-* worktrees, so it must not guess.
        let wts = vec![wt("memory-living", "a"), wt("memory-offline-search", "b")];
        let (jobs, _) = link(vec![job("Memory", "working")], &[], wts, &cfg(), NOW);
        let m = jobs.iter().find(|j| j.name == "Memory").unwrap();
        assert!(m.worktree_path.is_none());
        assert_eq!(m.place, "—"); // no cwd known, so no claim about where it is
    }

    #[test]
    fn attributes_by_transcript_directory() {
        // state.json has no worktreePath, but the transcript lives in the
        // worktree's project dir — the real-world "Memory" case.
        let mut j = job("Memory", "working");
        j.cwd = "/r".into();
        j.session_dir = "-r--claude-worktrees-memory-offline-search".into();
        let wts = vec![wt("memory-living", "a"), wt("memory-offline-search", "b")];
        let (jobs, wts) = link(vec![j], &[], wts, &cfg(), NOW);
        assert_eq!(jobs[0].place, "memory-offline-search");
        assert_eq!(find(&wts, "memory-offline-search").stage, Stage::Working);
        assert!(find(&wts, "memory-living").agents.is_empty());
    }

    #[test]
    fn attributes_by_live_cwd_and_overlays_status() {
        let mut j = job("Fixer", "working");
        j.id = "abc".into();
        j.cwd = "/r".into();
        let live = vec![LiveSession {
            id: Some("abc".into()),
            cwd: "/r/.claude/worktrees/x/crates/core".into(),
            kind: "background".into(),
            pid: Some(42),
            status: Some("waiting".into()),
            waiting_for: Some("permission prompt".into()),
            ..Default::default()
        }];
        let (jobs, wts) = link(vec![j], &live, vec![wt("x", "b")], &cfg(), NOW);
        assert_eq!(jobs[0].place, "x");
        assert_eq!(jobs[0].stage(), AgentStage::NeedsYou);
        assert_eq!(wts[0].stage, Stage::NeedsYou);
    }

    #[test]
    fn removed_worktree_is_flagged_or_superseded() {
        // The agent's recorded worktree was deleted after its work merged.
        let mut done = on(job("FileExplorer", "done"), "fix-timing-tests");
        done.worktree_gone = true;
        // Another agent's recorded worktree is gone too, but its transcript
        // shows it carried on in a different one.
        let mut moved = on(job("Mover", "working"), "old");
        moved.worktree_gone = true;
        moved.session_dir = "-r--claude-worktrees-new".into();
        let (jobs, wts) = link(vec![done, moved], &[], vec![wt("new", "b")], &cfg(), NOW);
        let done = jobs.iter().find(|j| j.name == "FileExplorer").unwrap();
        assert_eq!(done.place, "✗ fix-timing-tests");
        let moved = jobs.iter().find(|j| j.name == "Mover").unwrap();
        assert_eq!(moved.place, "new");
        assert!(!moved.worktree_gone);
        assert_eq!(wts[0].agents[0].name, "Mover");
    }

    #[test]
    fn exited_process_cwd_is_not_trusted() {
        // No pid => the CLI is reporting the launch dir, not where it works.
        let mut j = on(job("OpenCode", "working"), "x");
        j.id = "abc".into();
        let live = vec![LiveSession {
            id: Some("abc".into()),
            cwd: "/r".into(),
            kind: "background".into(),
            ..Default::default()
        }];
        let (jobs, _) = link(vec![j], &live, vec![wt("x", "b")], &cfg(), NOW);
        assert_eq!(jobs[0].place, "x");
        assert!(jobs[0].live_cwd.is_none());
    }

    fn interactive(name: &str, cwd: &str, status: &str) -> LiveSession {
        LiveSession {
            session_id: Some(format!("sid-{name}")),
            name: Some(name.into()),
            cwd: cwd.into(),
            kind: "interactive".into(),
            pid: Some(7),
            status: Some(status.into()),
            started_at: Some(NOW - 3600),
            ..Default::default()
        }
    }

    #[test]
    fn interactive_sessions_in_this_repo_are_listed() {
        let live = vec![
            interactive("here", "/r/.claude/worktrees/x", "busy"),
            interactive("root", "/r", "idle"),
            interactive("elsewhere", "/other/repo", "busy"),
            interactive("lookalike", "/r-two", "busy"), // prefix, not inside
        ];
        let (jobs, wts) = link(vec![], &live, vec![wt("x", "b")], &cfg(), NOW);
        let names: Vec<&str> = jobs.iter().map(|j| j.name.as_str()).collect();
        assert_eq!(names, vec!["here", "root"]); // working before idle
        assert_eq!(jobs[0].kind, JobKind::Interactive);
        assert_eq!(jobs[0].place, "x");
        assert_eq!(jobs[1].place, "main");
        assert_eq!(wts[0].stage, Stage::Working);

        let off = LinkCfg {
            interactive: false,
            ..cfg()
        };
        let (jobs, _) = link(vec![], &live, vec![], &off, NOW);
        assert!(jobs.is_empty());
    }

    #[test]
    fn repo_only_drops_other_repos_agents() {
        let mut mine = job("Mine", "working");
        mine.origin_cwd = "/r".into();
        let mut theirs = job("Theirs", "working");
        theirs.cwd = "/other".into();
        theirs.origin_cwd = "/other".into();
        let all = link(vec![mine.clone(), theirs.clone()], &[], vec![], &cfg(), NOW).0;
        assert_eq!(all.len(), 2);
        assert_eq!(
            all.iter().find(|j| j.name == "Theirs").unwrap().place,
            "other"
        );
        let c = LinkCfg {
            repo_only: true,
            ..cfg()
        };
        let scoped = link(vec![mine, theirs], &[], vec![], &c, NOW).0;
        assert_eq!(scoped.len(), 1);
        assert_eq!(scoped[0].place, "main");
    }

    #[test]
    fn hiding_finished_agents_keeps_them_on_their_worktree() {
        let mut old = on(job("Old", "done"), "x");
        old.updated_at = Some(NOW - 30 * 3600);
        let fresh = job("Fresh", "done");
        let c = LinkCfg {
            hide_finished_secs: Some(24 * 3600),
            orphan_rows: false,
            ..cfg()
        };
        let (jobs, wts) = link(vec![old, fresh], &[], vec![wt("x", "b")], &c, NOW);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].name, "Fresh");
        // The worktree still credits the agent that built it: ready for review.
        assert_eq!(wts[0].agents[0].name, "Old");
        assert_eq!(wts[0].stage, Stage::Review);
    }

    #[test]
    fn stages_cover_the_worktree_lifecycle() {
        let c = cfg();
        let classify = |w: Worktree, jobs: Vec<Job>| link(jobs, &[], vec![w], &c, NOW).1[0].stage;

        // Fresh unmerged work, nobody on it.
        assert_eq!(classify(wt("x", "b"), vec![]), Stage::Parked);
        // Same, untouched for longer than the stale window: probably dead.
        let mut old = wt("x", "b");
        old.last_commit = Some(NOW - 10 * DAY);
        assert_eq!(classify(old.clone(), vec![]), Stage::Stale);
        // …unless there are fresh uncommitted edits.
        let mut edited = old.clone();
        edited.dirty = 1;
        edited.last_change = Some(NOW - 30);
        assert_eq!(classify(edited, vec![]), Stage::Parked);
        // …or an agent is working on it right now.
        assert_eq!(
            classify(old.clone(), vec![on(job("A", "working"), "x")]),
            Stage::Working
        );
        // Already in the base branch (squash-merged): commits still "ahead".
        let mut merged = wt("x", "b");
        merged.landed = true;
        assert_eq!(classify(merged.clone(), vec![]), Stage::Merged);
        // A finished agent doesn't resurrect a merged worktree…
        assert_eq!(
            classify(merged.clone(), vec![on(job("A", "done"), "x")]),
            Stage::Merged
        );
        // …but a working one means it isn't dead yet.
        assert_eq!(
            classify(merged.clone(), vec![on(job("A", "working"), "x")]),
            Stage::Working
        );
        // Uncommitted work is never "merged".
        merged.landed = false;
        merged.dirty = 3;
        assert_eq!(classify(merged, vec![]), Stage::Parked);
        // No commits, no changes.
        let mut empty = wt("x", "b");
        empty.ahead = 0;
        empty.landed = true;
        assert_eq!(classify(empty, vec![]), Stage::Empty);
        // Agent finished, unmerged work left behind: yours to review.
        assert_eq!(
            classify(wt("x", "b"), vec![on(job("A", "done"), "x")]),
            Stage::Review
        );
        // Needs-you beats working when two agents share a worktree.
        assert_eq!(
            classify(
                wt("x", "b"),
                vec![on(job("A", "working"), "x"), on(job("B", "blocked"), "x")]
            ),
            Stage::NeedsYou
        );
    }

    #[test]
    fn worktrees_sort_by_stage_then_recency_and_track_last_active() {
        let mut stale = wt("stale", "b");
        stale.last_commit = Some(NOW - 9 * DAY);
        let mut busy = wt("busy", "b");
        busy.last_commit = Some(NOW - 5 * DAY);
        let mut parked_old = wt("parked-old", "b");
        parked_old.last_commit = Some(NOW - 2 * DAY);
        let parked_new = wt("parked-new", "b");
        let jobs = vec![on(job("A", "working"), "busy")]; // updated 60s ago
        let (_, wts) = link(
            jobs,
            &[],
            vec![stale, parked_old, busy, parked_new],
            &cfg(),
            NOW,
        );
        let order: Vec<&str> = wts.iter().map(|w| w.name.as_str()).collect();
        assert_eq!(order, vec!["busy", "parked-new", "parked-old", "stale"]);
        // The agent's heartbeat, not the 5-day-old commit, is the last sign of life.
        assert_eq!(wts[0].last_active, Some(NOW - 60));
    }

    #[test]
    fn encodes_project_dirs_like_claude_code() {
        assert_eq!(
            encode_project_dir("/Users/me/Dev/Repo/.claude/worktrees/open-code/"),
            "-Users-me-Dev-Repo--claude-worktrees-open-code"
        );
    }
}
