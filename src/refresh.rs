//! Background data refresh: gather collectors off the UI thread, publish into shared state.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use crate::app::DashboardData;
use crate::collect::git::RowKind;
use crate::collect::git::{self, Worktree};
use crate::collect::jobs::{self, Job};
use crate::collect::link::{link, LinkCfg};
use crate::collect::loc::{self, LocRow};
use crate::collect::prs;
use crate::config::Config;
use crate::widget::WidgetKind;

/// The live configuration, shared between the UI thread (which edits it from
/// the settings panel) and the refresh threads (which read it each tick).
pub type SharedCfg = Arc<Mutex<Config>>;

/// Every agent on disk: Claude Code's background jobs, plus Codex and Grok
/// Build sessions when enabled. (Interactive Claude sessions are added by `link`.)
fn gather_agents(cfg: &Config) -> Vec<jobs::Job> {
    let mut all = jobs::gather_jobs();
    if cfg.agents.codex {
        all.extend(crate::collect::codex::gather_codex());
    }
    if cfg.agents.grok {
        all.extend(crate::collect::grok::gather_grok());
    }
    all
}

fn link_cfg(root: &str, cfg: &Config) -> LinkCfg {
    LinkCfg {
        root: root.to_string(),
        repo_only: cfg.agents.repo_only,
        interactive: cfg.agents.interactive,
        orphan_rows: cfg.agents.orphan_rows,
        hide_finished_secs: (cfg.agents.hide_finished_hours > 0)
            .then(|| cfg.agents.hide_finished_hours as i64 * 3600),
        stale_secs: cfg.worktrees.stale_days.max(1) as i64 * 86_400,
    }
}

/// Publish the agents list and the worktrees it was joined against together,
/// so the two tables never disagree within a frame. `fresh_git` marks a publish
/// carrying newly gathered git data; a re-join of older worktrees (passing the
/// generation it read) is dropped for the worktree half if git data moved on.
fn publish_linked(
    data: &Arc<Mutex<DashboardData>>,
    jobs: Vec<Job>,
    mut wts: Vec<Worktree>,
    read_gen: Option<u64>,
) {
    // Checkouts outside the repo aren't covered by `git worktree list`, so
    // their branch is read here (before taking the lock).
    for w in wts.iter_mut().filter(|w| w.branch.is_empty()) {
        if w.kind == RowKind::External {
            w.branch = git::head_branch(&w.path);
        }
    }
    let mut d = data.lock().unwrap();
    match read_gen {
        None => {
            d.worktrees = wts;
            d.wt_gen += 1;
        }
        Some(g) if g == d.wt_gen => d.worktrees = wts,
        Some(_) => {} // newer git data landed meanwhile — keep it
    }
    d.jobs = jobs;
    d.rev += 1;
}

/// Re-read the agents and re-join them to the last-published worktrees. Cheap
/// (a handful of small files), so it runs on the fast cadence and right after a
/// settings change.
pub fn relink(root: &str, data: &Arc<Mutex<DashboardData>>, cfg: &SharedCfg) {
    let c = cfg.lock().unwrap().clone();
    let (wts, live, gen) = {
        let d = data.lock().unwrap();
        (d.worktrees.clone(), d.live.clone(), d.wt_gen)
    };
    let now = chrono::Utc::now().timestamp();
    let (jobs, wts) = link(gather_agents(&c), &live, wts, &link_cfg(root, &c), now);
    publish_linked(data, jobs, wts, Some(gen));
}

pub fn publish_worktrees(data: &Arc<Mutex<DashboardData>>, wts: Vec<Worktree>) {
    let mut d = data.lock().unwrap();
    d.worktrees = wts;
    d.rev += 1;
}

pub fn publish_loc(data: &Arc<Mutex<DashboardData>>, loc: Vec<LocRow>) {
    let mut d = data.lock().unwrap();
    d.loc = loc;
    d.rev += 1;
}

pub fn publish_usage(data: &Arc<Mutex<DashboardData>>, totals: crate::collect::usage::UsageTotals) {
    let mut d = data.lock().unwrap();
    d.usage = Some(totals);
    d.rev += 1;
}

pub fn publish_activity(data: &Arc<Mutex<DashboardData>>, timestamps_ms: Vec<i64>) {
    // Daily prompt cadence drives the full-history detail view. (The dashboard
    // Rate widget gets its token-rate trend from the usage scan, not here.)
    let counts = crate::collect::activity::daily_counts(&timestamps_ms);
    let mut d = data.lock().unwrap();
    d.activity = counts;
    d.rev += 1;
}

pub fn publish_containers(
    data: &Arc<Mutex<DashboardData>>,
    list: Vec<crate::collect::docker::Container>,
) {
    let mut d = data.lock().unwrap();
    d.containers = list;
    d.rev += 1;
}

pub fn publish_endpoints(
    data: &Arc<Mutex<DashboardData>>,
    list: Vec<crate::collect::ports::Endpoint>,
) {
    let mut d = data.lock().unwrap();
    d.endpoints = list;
    d.rev += 1;
}

pub fn publish_tools(data: &Arc<Mutex<DashboardData>>, list: Vec<crate::collect::tools::ToolStat>) {
    let mut d = data.lock().unwrap();
    d.tools = list;
    d.rev += 1;
}

pub fn publish_skills(data: &Arc<Mutex<DashboardData>>, list: Vec<crate::collect::skills::Skill>) {
    let mut d = data.lock().unwrap();
    d.skills = list;
    d.rev += 1;
}

/// Gather everything except the network `git fetch` and publish it. This is the
/// per-tick work of the slow loop; `git fetch` is throttled separately.
/// (Skill usage is scanned on the cost thread, alongside the transcript walk.)
///
/// Collectors for widgets the user has hidden are skipped entirely — a
/// Jobs + Worktrees dashboard runs no `docker`, `tokei` or port probes.
fn gather_all(root: &str, data: &Arc<Mutex<DashboardData>>, cfg: &SharedCfg) {
    let c = cfg.lock().unwrap().clone();
    let on = c.enabled_widgets();
    let has = |k: WidgetKind| on.contains(&k);

    let overview = has(WidgetKind::Overview);
    if overview || has(WidgetKind::Worktrees) || has(WidgetKind::Jobs) {
        let mut wts = git::gather_worktrees(root);
        let mut open = Vec::new();
        if c.worktrees.pull_requests && (overview || has(WidgetKind::Worktrees)) {
            open = prs::open_prs(root);
            prs::attach(&mut wts, &open, prs::has_commits_beyond);
        }
        data.lock().unwrap().open_prs = open;
        let live = { data.lock().unwrap().live.clone() };
        let now = chrono::Utc::now().timestamp();
        let (jobs, wts) = link(gather_agents(&c), &live, wts, &link_cfg(root, &c), now);
        publish_linked(data, jobs, wts, None);
    }
    if has(WidgetKind::Code) {
        publish_loc(data, loc::loc_rows(root));
    }
    if has(WidgetKind::Activity) {
        publish_activity(data, crate::collect::activity::read_history());
    }
    if has(WidgetKind::Docker) {
        publish_containers(data, crate::collect::docker::gather_containers());
    }
    if has(WidgetKind::Ports) {
        // Re-read from disk so hand edits to `[[endpoints]]` apply live.
        publish_endpoints(
            data,
            crate::collect::ports::gather_endpoints(&crate::config::load(), root),
        );
    }
}

/// One full gather + publish, including a `git fetch` (used at startup and on
/// the manual `r` refresh, where the user expects freshly fetched remotes).
pub fn refresh_now(root: &str, data: &Arc<Mutex<DashboardData>>, cfg: &SharedCfg) {
    git::fetch_origin(root);
    gather_all(root, data, cfg);
}

/// Spawn the slow (10 s) refresh loop and a fast (2 s) jobs loop.
/// Both threads share the same returned stop flag.
pub fn spawn(root: String, data: Arc<Mutex<DashboardData>>, cfg: SharedCfg) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));

    // Slow thread: worktrees/loc/jobs/activity/docker/endpoints/repo every 10 s.
    // `git fetch` is network-bound, so it's throttled to every 6th tick (~60 s)
    // rather than run every 10 s.
    let s = stop.clone();
    let root2 = root.clone();
    let data2 = data.clone();
    let cfg2 = cfg.clone();
    thread::spawn(move || {
        // Show local state straight away: the first `git fetch` below can take
        // several seconds on a slow network, and the tables shouldn't sit
        // empty behind it.
        gather_all(&root2, &data2, &cfg2);
        // Ticks left before the next fetch: it runs on the first tick, then
        // every 6th.
        let mut until_fetch: u32 = 0;
        while !s.load(Ordering::Relaxed) {
            if until_fetch == 0 {
                git::fetch_origin(&root2);
                until_fetch = 6;
            }
            until_fetch -= 1;
            gather_all(&root2, &data2, &cfg2);
            // Sleep in 100 ms slices so the stop flag is checked promptly.
            for _ in 0..100 {
                if s.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    });

    // Fast thread: jobs every 2 s (20 × 100 ms ticks) — the one widget that
    // genuinely benefits from a tight cadence (live agent state). Every third
    // tick (~6 s) it also asks the `claude` CLI which sessions are live.
    let s = stop.clone();
    let data3 = data.clone();
    let cfg3 = cfg.clone();
    let root3 = root.clone();
    thread::spawn(move || {
        let mut tick: u32 = 0;
        while !s.load(Ordering::Relaxed) {
            let on = { cfg3.lock().unwrap().enabled_widgets() };
            let agents = [
                WidgetKind::Overview,
                WidgetKind::Jobs,
                WidgetKind::Worktrees,
            ];
            if agents.iter().any(|k| on.contains(k)) {
                if tick.is_multiple_of(3) {
                    let live = crate::collect::agents::gather_live();
                    data3.lock().unwrap().live = live;
                }
                // Re-join against the last-published worktrees (refreshed by the
                // slow thread) so stages and orphan rows track agent state.
                relink(&root3, &data3, &cfg3);
            }
            tick = tick.wrapping_add(1);
            for _ in 0..20 {
                if s.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    });

    // Cost thread: usage + tool-use + skill scans every 10 s (100 × 100 ms ticks).
    // All three walk the transcripts, so they share this thread's cadence.
    let s = stop.clone();
    let root_cost = root.clone();
    thread::spawn(move || {
        let mut prices_fetched = false;
        let mut cache = crate::collect::usage::UsageCache::new();
        let mut tool_cache = crate::collect::tools::ToolCache::new();
        let mut skill_cache = crate::collect::skills::SkillCache::new();
        while !s.load(Ordering::Relaxed) {
            // Each transcript scan runs only while a widget that shows it is on.
            let on = { cfg.lock().unwrap().enabled_widgets() };
            if on.contains(&WidgetKind::Cost) || on.contains(&WidgetKind::Activity) {
                if !prices_fetched {
                    // Best-effort live price refresh, once; ignore result.
                    let _ = crate::collect::pricing::fetch_litellm();
                    prices_fetched = true;
                }
                publish_usage(&data, crate::collect::usage::scan_all(&mut cache));
            }
            if on.contains(&WidgetKind::Procs) {
                let now_ms = chrono::Utc::now().timestamp_millis();
                publish_tools(
                    &data,
                    crate::collect::tools::scan_tools(&mut tool_cache, now_ms, 7),
                );
            }
            if on.contains(&WidgetKind::Repo) {
                publish_skills(
                    &data,
                    crate::collect::skills::scan_skills(&mut skill_cache, &root_cost),
                );
            }
            for _ in 0..100 {
                if s.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
    });

    stop
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publish_swaps_only_its_slice() {
        let data = Arc::new(Mutex::new(DashboardData::default()));
        // Seed the loc slice so we can prove worktrees publish doesn't clobber it.
        data.lock().unwrap().loc.push(LocRow {
            language: "Rust".into(),
            files: 1,
            lines: 13,
            code: 10,
        });

        publish_worktrees(
            &data,
            vec![Worktree {
                name: "x".into(),
                path: String::new(),
                branch: String::new(),
                ahead: 0,
                ..Default::default()
            }],
        );

        let d = data.lock().unwrap();
        assert_eq!(d.worktrees.len(), 1);
        assert_eq!(d.loc.len(), 1); // untouched
    }

    fn named(name: &str) -> Worktree {
        Worktree {
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn stale_rejoin_never_overwrites_newer_git_data() {
        let data = Arc::new(Mutex::new(DashboardData::default()));
        // The fast thread reads generation 0, then the slow thread publishes
        // fresh git data before the fast thread's re-join lands.
        let read_gen = data.lock().unwrap().wt_gen;
        publish_linked(&data, vec![], vec![named("fresh")], None);
        publish_linked(
            &data,
            vec![Job::default()],
            vec![named("old")],
            Some(read_gen),
        );
        let d = data.lock().unwrap();
        assert_eq!(d.worktrees[0].name, "fresh"); // git half kept
        assert_eq!(d.jobs.len(), 1); // agent half still applied
        assert_eq!(d.rev, 2);
    }

    #[test]
    fn link_cfg_maps_settings() {
        let mut cfg = Config::default();
        assert_eq!(link_cfg("/r", &cfg).hide_finished_secs, None); // 0 = never
        cfg.agents.hide_finished_hours = 24;
        cfg.worktrees.stale_days = 7;
        let l = link_cfg("/r", &cfg);
        assert_eq!(l.hide_finished_secs, Some(86_400));
        assert_eq!(l.stale_secs, 7 * 86_400);
        assert_eq!(l.root, "/r");
    }
}
