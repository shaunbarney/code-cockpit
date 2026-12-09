//! Grok Build (xAI's coding agent; the CLI that took over Cursor's agent
//! harness) sessions, as agents in the same Jobs table.
//!
//! Grok keeps each session in its own directory,
//! `~/.grok/sessions/<url-encoded cwd>/<session id>/` (or under `$GROK_HOME`):
//! - `summary.json`: the index entry: working directory, generated title, model,
//!   reasoning effort, timestamps, the last turn's one-line summary, and
//!   `session_kind` (sub-agent forks live in the same tree);
//! - `events.jsonl`: lifecycle events: `turn_started` / `turn_ended`, and
//!   `permission_requested` / `permission_resolved` around each tool call;
//! - `updates.jsonl`: the conversation stream (messages, thoughts, tool calls).
//!
//! `~/.grok/active_sessions.json` lists the sessions a running Grok process has
//! open (with its pid), which is what separates "idle at its prompt" from "closed".
//!
//! Read-only and best-effort: no Grok install or an unreadable file just means
//! fewer (or no) Grok rows.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use super::jobs::{iso_to_epoch, Job, JobEvent, Tool};

/// Closed sessions are listed for this long after they last did anything.
const RECENT_SECS: i64 = 7 * 86_400;
/// On the first look at a long `events.jsonl`, only this much of its tail is read.
const FIRST_READ_CAP: u64 = 8 * 1024 * 1024;
/// Tail of `updates.jsonl` read for "what is it doing right now" and which
/// paths it has been touching.
const DOING_TAIL: u64 = 512 * 1024;
/// Most recent touched paths kept per session.
const TOUCHED_KEEP: usize = 60;
/// Tail of `updates.jsonl` read for the drill-in timeline.
const TIMELINE_TAIL: u64 = 512 * 1024;

/// `$GROK_HOME`, else `~/.grok`.
pub fn grok_home() -> Option<PathBuf> {
    match std::env::var_os("GROK_HOME") {
        Some(h) if !h.is_empty() => Some(PathBuf::from(h)),
        _ => dirs::home_dir().map(|h| h.join(".grok")),
    }
}

fn str_at<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

/// First non-empty line of `text`, bounded.
fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .chars()
        .take(300)
        .collect()
}

/// The fields of `summary.json` the Jobs row uses.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Meta {
    pub id: String,
    pub cwd: String,
    pub title: String,
    pub model: String,
    pub effort: String,
    pub created_at: Option<i64>,
    pub last_active: Option<i64>,
    /// The latest turn's one-line summary (or the session recap).
    pub last_summary: String,
    /// A sub-agent fork rather than a session you started.
    pub subagent: bool,
}

pub fn parse_summary(json: &str) -> Option<Meta> {
    let v: Value = serde_json::from_str(json).ok()?;
    let info = v.get("info");
    let id = info
        .map(|i| str_at(i, "id"))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| str_at(&v, "agent_id"))
        .to_string();
    let title = [str_at(&v, "generated_title"), str_at(&v, "session_summary")]
        .into_iter()
        .map(str::trim)
        .find(|t| !t.is_empty())
        .unwrap_or("")
        .to_string();
    let last_summary = [str_at(&v, "last_turn_summary"), str_at(&v, "last_recap")]
        .into_iter()
        .map(first_line)
        .find(|t| !t.is_empty())
        .unwrap_or_default();
    Some(Meta {
        id,
        cwd: info.map(|i| str_at(i, "cwd")).unwrap_or("").to_string(),
        title,
        model: str_at(&v, "current_model_id").to_string(),
        effort: str_at(&v, "reasoning_effort").to_string(),
        created_at: iso_to_epoch(str_at(&v, "created_at")),
        last_active: iso_to_epoch(str_at(&v, "last_active_at"))
            .or_else(|| iso_to_epoch(str_at(&v, "updated_at"))),
        last_summary,
        // A `/fork` you made is a session of its own; only sub-agent forks hide.
        subagent: str_at(&v, "session_kind").contains("subagent"),
    })
}

/// Turn state folded out of `events.jsonl`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Turns {
    pub turns: u32,
    /// A turn has started and not yet ended.
    pub open: bool,
    /// Tool permissions asked for and not yet answered.
    pub pending: u32,
    /// The tool the newest unanswered permission is for.
    pub pending_tool: String,
    /// How the last turn ended (`completed`, `error`, `cancelled`).
    pub outcome: String,
    /// A goal run paused itself (planner failed, no progress, infra) and is
    /// waiting for you. A pause you asked for (`user`) isn't recorded.
    pub goal_paused: Option<String>,
}

/// Fold one `events.jsonl` line into the turn state.
pub fn fold_event(t: &mut Turns, line: &str) {
    // Most lines are `phase_changed` noise; only parse the few that matter.
    if !(line.contains("\"turn_") || line.contains("\"permission_") || line.contains("\"goal_")) {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return;
    };
    match str_at(&v, "type") {
        "turn_started" => {
            t.turns += 1;
            t.open = true;
            t.pending = 0;
            t.goal_paused = None;
        }
        "goal_auto_paused" => {
            let reason = str_at(&v, "reason");
            t.goal_paused = (reason != "user").then(|| reason.replace('_', " "));
        }
        "goal_planner_fired" => t.goal_paused = None,
        "turn_ended" => {
            t.open = false;
            t.pending = 0;
            t.outcome = str_at(&v, "outcome").to_string();
        }
        "permission_requested" => {
            t.pending += 1;
            t.pending_tool = str_at(&v, "tool_name").to_string();
        }
        "permission_resolved" => t.pending = t.pending.saturating_sub(1),
        _ => {}
    }
}

#[derive(Default)]
struct Scan {
    offset: u64,
    turns: Turns,
}

fn scans() -> &'static Mutex<HashMap<PathBuf, Scan>> {
    static SCANS: OnceLock<Mutex<HashMap<PathBuf, Scan>>> = OnceLock::new();
    SCANS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Fold whatever was appended to an `events.jsonl` since the last call.
fn turns_of(path: &Path) -> Turns {
    let Ok(len) = std::fs::metadata(path).map(|m| m.len()) else {
        return Turns::default();
    };
    let Ok(mut cache) = scans().lock() else {
        return Turns::default();
    };
    let scan = cache.entry(path.to_path_buf()).or_default();
    if len < scan.offset {
        *scan = Scan::default();
    }
    if len > scan.offset {
        if scan.offset == 0 && len > FIRST_READ_CAP {
            // Lands mid-line; that fragment fails to parse and is skipped.
            scan.offset = len - FIRST_READ_CAP;
        }
        let mut buf = Vec::new();
        let read = std::fs::File::open(path).and_then(|mut f| {
            f.seek(SeekFrom::Start(scan.offset))?;
            f.take(len - scan.offset).read_to_end(&mut buf)
        });
        if read.is_ok() {
            // Whole lines only: a half-written last line is read next time.
            if let Some(end) = buf.iter().rposition(|&b| b == b'\n') {
                for line in buf[..end].split(|&b| b == b'\n') {
                    fold_event(&mut scan.turns, &String::from_utf8_lossy(line));
                }
                scan.offset += end as u64 + 1;
            }
        }
    }
    scan.turns.clone()
}

/// One step of the conversation in `updates.jsonl`.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    User(String),
    Thought(String),
    Said(String),
    Tool(String),
    TurnDone(String),
    /// The model call is being retried (`retrying`) or gave up (`failed`,
    /// `exhausted`: spending limit, rate limit…).
    Retry {
        gave_up: bool,
        why: String,
    },
}

fn step_of(line: &str) -> Option<Step> {
    let v: Value = serde_json::from_str(line).ok()?;
    let u = v.get("params")?.get("update")?;
    let text = || {
        u.get("content")
            .and_then(|c| c.get("text"))
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .to_string()
    };
    match str_at(u, "sessionUpdate") {
        "user_message_chunk" => Some(Step::User(text())),
        "agent_thought_chunk" => Some(Step::Thought(text())),
        "agent_message_chunk" => Some(Step::Said(text())),
        "tool_call" => Some(Step::Tool(str_at(u, "title").to_string())),
        "turn_completed" => Some(Step::TurnDone(str_at(u, "stop_reason").to_string())),
        "retry_state" => {
            let why = [str_at(u, "message"), str_at(u, "reason")]
                .into_iter()
                .find(|t| !t.is_empty())
                .unwrap_or("model unavailable");
            // `API error (status 402 …): team:spending-limit: You have …` -> the human part.
            let why = why.rsplit(": ").next().unwrap_or(why);
            Some(Step::Retry {
                gave_up: str_at(u, "type") != "retrying",
                why: first_line(why),
            })
        }
        _ => None,
    }
}

/// Collapse streamed chunks: consecutive pieces of one message become one step.
fn steps(text: &str) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    for step in text.lines().filter_map(step_of) {
        match (out.last_mut(), step) {
            (Some(Step::Said(acc)), Step::Said(more))
            | (Some(Step::Thought(acc)), Step::Thought(more))
            | (Some(Step::User(acc)), Step::User(more)) => acc.push_str(&more),
            (_, step) => out.push(step),
        }
    }
    out
}

fn read_tail(path: &Path, bytes: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(bytes))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// "What is it doing right now", from the newest conversation steps: the
/// latest thing it said or thought, else the tool it's running, else what it
/// was asked.
pub fn current_activity(updates_tail: &str) -> String {
    let all = steps(updates_tail);
    for step in all.iter().rev() {
        match step {
            Step::Said(t) | Step::Thought(t) if !first_line(t).is_empty() => return first_line(t),
            Step::Tool(t) if !t.trim().is_empty() => return format!("running {}", first_line(t)),
            Step::User(t) if !first_line(t).is_empty() => {
                return format!("asked: {}", first_line(t))
            }
            Step::Retry { why, .. } => return format!("retrying: {why}"),
            _ => {}
        }
    }
    String::new()
}

/// Paths the agent's tool calls referred to, oldest first: file arguments
/// (`file_path`, `target_file`, `path`, …) and the paths and `cd` targets in
/// terminal commands, resolved against the session's `cwd`.
pub fn touched_paths(updates_tail: &str, cwd: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in updates_tail.lines() {
        // Each call is logged as `tool_call` then repeated in updates; the
        // first is enough.
        if !line.contains("\"tool_call\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(input) = v
            .get("params")
            .and_then(|p| p.get("update"))
            .and_then(|u| u.get("rawInput"))
            .and_then(|r| r.as_object())
        else {
            continue;
        };
        for (key, val) in input {
            let Some(s) = val.as_str() else { continue };
            if key == "command" {
                out.extend(crate::util::paths_in(s, cwd));
            } else if s.starts_with('/') && !s.contains('\n') {
                out.push(crate::util::normalize_path(s));
            }
        }
    }
    let skip = out.len().saturating_sub(TOUCHED_KEEP);
    out.split_off(skip)
}

/// What the conversation tail says about a session, beyond `summary.json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Signals {
    /// What it's doing right now (or, finished, its last words).
    pub doing: String,
    /// The end of its latest message (for spotting a question to you).
    pub final_text: String,
    /// The model call gave up (spending limit, rate limit) and nothing has
    /// happened since: it's stuck until you act.
    pub stuck: Option<String>,
}

impl Signals {
    pub fn doing(text: &str) -> Signals {
        Signals {
            doing: text.to_string(),
            ..Default::default()
        }
    }
}

/// Is the newest meaningful step a retry that gave up?
fn stuck_on(all: &[Step]) -> Option<String> {
    match all.iter().rev().find(|s| !matches!(s, Step::Thought(_)))? {
        Step::Retry { gave_up: true, why } => Some(why.clone()),
        _ => None,
    }
}

/// The end of the agent's latest message.
fn final_text(all: &[Step]) -> String {
    all.iter()
        .rev()
        .find_map(|s| match s {
            Step::Said(x) if !x.trim().is_empty() => {
                let c: Vec<char> = x.chars().collect();
                Some(c[c.len().saturating_sub(800)..].iter().collect())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// What a session's `updates.jsonl` tail says, cached until the file grows.
#[derive(Clone, Default)]
struct TailInfo {
    len: u64,
    activity: String,
    said: String,
    final_text: String,
    stuck: Option<String>,
    touched: Vec<String>,
    prs: Vec<String>,
}

fn tails() -> &'static Mutex<HashMap<PathBuf, TailInfo>> {
    static TAILS: OnceLock<Mutex<HashMap<PathBuf, TailInfo>>> = OnceLock::new();
    TAILS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn tail_info(updates: &Path, cwd: &str) -> TailInfo {
    let len = std::fs::metadata(updates).map(|m| m.len()).unwrap_or(0);
    if let Some(hit) = tails()
        .lock()
        .ok()
        .and_then(|c| c.get(updates).filter(|t| t.len == len).cloned())
    {
        return hit;
    }
    let info = read_tail(updates, DOING_TAIL)
        .map(|t| {
            let all = steps(&t);
            TailInfo {
                len,
                activity: current_activity(&t),
                said: last_said(&t),
                final_text: final_text(&all),
                stuck: stuck_on(&all),
                touched: crate::util::checkouts_of(&touched_paths(&t, cwd)),
                prs: {
                    let mut prs = Vec::new();
                    for s in &all {
                        if let Step::Said(x) | Step::Tool(x) = s {
                            crate::util::merge_prs(&mut prs, crate::util::pr_numbers(x));
                        }
                    }
                    prs
                },
            }
        })
        .unwrap_or_default();
    if let Ok(mut c) = tails().lock() {
        c.insert(updates.to_path_buf(), info.clone());
    }
    info
}

/// The agent's final message in a chunk of `updates.jsonl`: how a finished
/// session ended when Grok wrote no turn summary.
pub fn last_said(updates_tail: &str) -> String {
    steps(updates_tail)
        .iter()
        .rev()
        .find_map(|s| match s {
            Step::Said(t) if !first_line(t).is_empty() => Some(first_line(t)),
            _ => None,
        })
        .unwrap_or_default()
}

/// Turn one session into a Jobs row. `live` is whether a running Grok process
/// has it open (`None` = couldn't tell).
pub fn to_job(
    m: &Meta,
    t: &Turns,
    dir: &Path,
    mtime: i64,
    live: Option<bool>,
    sig: &Signals,
    now: i64,
) -> Job {
    let age = now - mtime;
    let doing = sig.doing.as_str();
    // What it's waiting on you for. Only a session still open can be waiting.
    let needs: Option<String> = match (t.open, live) {
        (_, Some(false)) => None,
        // A permission nobody has answered (a moment's grace: most are
        // auto-approved), or its model calls gave up.
        (true, _) if t.pending > 0 && age > 5 => Some(format!("approve {}", t.pending_tool)),
        (true, _) => sig.stuck.clone(),
        (false, None) => None,
        (false, Some(true)) => {
            if let Some(why) = &sig.stuck {
                Some(why.clone())
            } else if matches!(t.outcome.as_str(), "error" | "cancelled") {
                Some(format!("turn ended ({}) — waiting for you", t.outcome))
            } else if let Some(reason) = &t.goal_paused {
                Some(format!("goal paused ({reason})"))
            } else {
                super::jobs::question_in(&sig.final_text)
            }
        }
    };
    let state = match (t.open, live) {
        _ if needs.is_some() => "blocked",
        (true, Some(true)) => "working",
        (true, Some(false)) if age > 120 => "stopped",
        (true, None) if age > 900 => "stopped",
        (true, _) => "working",
        (false, Some(true)) => "idle",
        (false, _) if t.outcome == "error" => "failed",
        (false, _) => "done",
    };
    let short_id: String = {
        let c: Vec<char> = m.id.chars().collect();
        c[c.len().saturating_sub(8)..].iter().collect()
    };
    let name = if m.title.is_empty() {
        short_id
    } else {
        m.title.clone()
    };
    let detail = if state == "working" && !doing.is_empty() {
        doing.to_string()
    } else if !m.last_summary.is_empty() {
        m.last_summary.clone()
    } else {
        doing.to_string()
    };
    Job {
        id: format!("grok:{}", m.id),
        name,
        state: state.to_string(),
        tempo: if state == "working" && age <= 60 {
            "active".to_string()
        } else {
            String::new()
        },
        cwd: m.cwd.clone(),
        origin_cwd: m.cwd.clone(),
        live_cwd: (!m.cwd.is_empty()).then(|| m.cwd.clone()),
        created_at: m.created_at,
        updated_at: Some(mtime.max(m.last_active.unwrap_or(0))),
        detail,
        needs: needs.unwrap_or_default(),
        model: m.model.clone(),
        effort: m.effort.clone(),
        session_id: m.id.clone(),
        transcript: Some(dir.join("updates.jsonl").to_string_lossy().into_owned()),
        tool: Tool::Grok,
        ..Default::default()
    }
}

/// Session ids a still-running Grok process has open, from
/// `active_sessions.json`. A crashed process can leave entries behind, so each
/// pid is checked with `alive`.
pub fn parse_active(json: &str, alive: &dyn Fn(u32) -> bool) -> HashSet<String> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return HashSet::new();
    };
    items
        .iter()
        .filter(|v| {
            v.get("pid")
                .and_then(|p| p.as_u64())
                .map_or(true, |p| alive(p as u32))
        })
        .filter_map(|v| v.get("session_id").and_then(|s| s.as_str()))
        .map(str::to_string)
        .collect()
}

/// Is a process with this pid running? (`ps` exits non-zero when it isn't.)
fn pid_alive(pid: u32) -> bool {
    Command::new("ps")
        .args(["-p", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn mtime_secs(path: &Path) -> Option<i64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

/// Grok sessions under `home` as Jobs rows: every open one, plus closed ones
/// active within `RECENT_SECS`. Sub-agent forks and sessions nothing was ever
/// asked of are left out.
pub fn gather_in(home: &Path, live: Option<&HashSet<String>>, now: i64) -> Vec<Job> {
    let Ok(groups) = std::fs::read_dir(home.join("sessions")) else {
        return vec![];
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for group in groups.flatten().map(|e| e.path()).filter(|p| p.is_dir()) {
        let Ok(sessions) = std::fs::read_dir(&group) else {
            continue;
        };
        for dir in sessions.flatten().map(|e| e.path()) {
            let id = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let is_live = live.map(|l| l.contains(&id));
            // Newest write to any of the files that change while it works.
            let Some(mtime) = ["updates.jsonl", "events.jsonl", "summary.json"]
                .iter()
                .filter_map(|f| mtime_secs(&dir.join(f)))
                .max()
            else {
                continue;
            };
            if is_live != Some(true) && now - mtime > RECENT_SECS {
                continue;
            }
            let Some(meta) = std::fs::read_to_string(dir.join("summary.json"))
                .ok()
                .and_then(|s| parse_summary(&s))
            else {
                continue;
            };
            let events = dir.join("events.jsonl");
            seen.insert(events.clone());
            let turns = turns_of(&events);
            if meta.subagent || meta.id.is_empty() || turns.turns == 0 {
                continue;
            }
            let updates = dir.join("updates.jsonl");
            seen.insert(updates.clone());
            let tail = tail_info(&updates, &meta.cwd);
            let doing = if turns.open {
                tail.activity
            } else if meta.last_summary.is_empty() {
                tail.said
            } else {
                String::new()
            };
            let sig = Signals {
                doing,
                final_text: tail.final_text,
                stuck: tail.stuck,
            };
            let mut job = to_job(&meta, &turns, &dir, mtime, is_live, &sig, now);
            job.touched = tail.touched;
            job.prs = tail.prs;
            job.tokens = std::fs::read_to_string(dir.join("usage.json"))
                .ok()
                .and_then(|u| serde_json::from_str::<Value>(&u).ok())
                .and_then(|u| u.get("session")?.get("totalTokens")?.as_u64())
                .unwrap_or(0);
            out.push(job);
        }
    }
    if let Ok(mut cache) = scans().lock() {
        cache.retain(|p, _| seen.contains(p) || !p.starts_with(home));
    }
    if let Ok(mut cache) = tails().lock() {
        cache.retain(|p, _| seen.contains(p) || !p.starts_with(home));
    }
    out
}

/// Every Grok Build session worth showing (empty when Grok isn't installed).
pub fn gather_grok() -> Vec<Job> {
    let Some(home) = grok_home() else {
        return vec![];
    };
    if !home.join("sessions").is_dir() {
        return vec![];
    }
    let live = std::fs::read_to_string(home.join("active_sessions.json"))
        .ok()
        .map(|s| parse_active(&s, &pid_alive));
    gather_in(&home, live.as_ref(), chrono::Utc::now().timestamp())
}

/// The session's conversation as timeline events (newest `tail`).
pub fn parse_timeline(text: &str, tail: usize) -> Vec<JobEvent> {
    let mut out: Vec<JobEvent> = steps(text)
        .into_iter()
        .filter_map(|s| {
            let (state, detail) = match s {
                Step::User(t) => ("you", first_line(&t)),
                Step::Said(t) => ("grok", first_line(&t)),
                Step::Tool(t) => ("tool", first_line(&t)),
                Step::TurnDone(r) => ("done", format!("turn finished ({r})")),
                Step::Thought(_) => return None,
                Step::Retry { gave_up, why } => (if gave_up { "failed" } else { "retry" }, why),
            };
            (!detail.is_empty()).then(|| JobEvent {
                at: 0,
                state: state.to_string(),
                detail,
                text: String::new(),
            })
        })
        .collect();
    let skip = out.len().saturating_sub(tail);
    out.split_off(skip)
}

/// Read the newest `tail` timeline events from a session's `updates.jsonl`.
pub fn read_timeline(updates: &str, tail: usize) -> Vec<JobEvent> {
    read_tail(Path::new(updates), TIMELINE_TAIL)
        .map(|t| parse_timeline(&t, tail))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::jobs::AgentStage;

    const SUMMARY: &str = r#"{"info":{"id":"01a25880-54d4-71d1-aa25-6c23153a55e7","cwd":"/r/.grok/worktrees/r/plug"},
        "agent_id":"ag1.x","session_summary":"Understand the Supabase plugin","generated_title":"Supabase",
        "created_at":"2026-12-09T01:52:15.086017Z","updated_at":"2026-12-09T02:10:36.701165Z",
        "last_active_at":"2026-12-09T02:10:36.701165Z","current_model_id":"grok-4.7","reasoning_effort":"xhigh",
        "last_turn_summary":"Local Supabase 0.2.0: Docker stack, no account"}"#;

    fn ev(kind: &str, extra: &str) -> String {
        format!(r#"{{"ts":"2026-12-09T01:52:33.000Z","type":"{kind}"{extra}}}"#)
    }
    fn upd(kind: &str, body: &str) -> String {
        format!(
            r#"{{"timestamp":1,"method":"session/update","params":{{"sessionId":"s","update":{{"sessionUpdate":"{kind}"{body}}}}}}}"#
        )
    }
    fn text(t: &str) -> String {
        format!(r#","content":{{"type":"text","text":"{t}"}}"#)
    }
    fn turns(lines: &[String]) -> Turns {
        let mut t = Turns::default();
        for l in lines {
            fold_event(&mut t, l);
        }
        t
    }

    #[test]
    fn summary_gives_identity_place_model_and_last_result() {
        let m = parse_summary(SUMMARY).unwrap();
        assert_eq!(m.id, "01a25880-54d4-71d1-aa25-6c23153a55e7");
        assert_eq!(m.cwd, "/r/.grok/worktrees/r/plug");
        assert_eq!(m.title, "Supabase");
        assert_eq!((m.model.as_str(), m.effort.as_str()), ("grok-4.7", "xhigh"));
        assert_eq!(
            m.last_summary,
            "Local Supabase 0.2.0: Docker stack, no account"
        );
        assert!(m.created_at.is_some() && m.last_active.is_some() && !m.subagent);

        let fork = r#"{"info":{"id":"c","cwd":"/r"},"parent_session_id":"p","session_kind":"subagent_fork"}"#;
        assert!(parse_summary(fork).unwrap().subagent);
        // Untitled yet: empty title, so the row falls back to the id.
        let fresh = r#"{"info":{"id":"01a25862-719a-7530-bd68-a17d84e10d2b","cwd":"/r"},"session_summary":""}"#;
        assert_eq!(parse_summary(fresh).unwrap().title, "");
    }

    #[test]
    fn events_track_turns_and_unanswered_permissions() {
        let mut lines = vec![
            ev("phase_changed", r#","phase":"streaming_text""#),
            ev("turn_started", ""),
            ev("permission_requested", r#","tool_name":"read_file""#),
            ev(
                "permission_resolved",
                r#","tool_name":"read_file","decision":"allow""#,
            ),
        ];
        let t = turns(&lines);
        assert!(t.open && t.turns == 1 && t.pending == 0);
        lines.push(ev(
            "permission_requested",
            r#","tool_name":"run_terminal_command""#,
        ));
        let t = turns(&lines);
        assert_eq!(
            (t.pending, t.pending_tool.as_str()),
            (1, "run_terminal_command")
        );
        lines.push(ev("turn_ended", r#","outcome":"error""#));
        let t = turns(&lines);
        assert!(!t.open && t.pending == 0);
        assert_eq!(t.outcome, "error");
    }

    #[test]
    fn stage_follows_the_turn_permissions_and_whether_it_is_open() {
        let m = parse_summary(SUMMARY).unwrap();
        let dir = Path::new("/h/sessions/g/s");
        let now = 10_000;
        let working = turns(&[ev("turn_started", "")]);
        let mut asking = working.clone();
        asking.pending = 1;
        asking.pending_tool = "run_terminal_command".into();
        let done = turns(&[
            ev("turn_started", ""),
            ev("turn_ended", r#","outcome":"completed""#),
        ]);
        let failed = turns(&[
            ev("turn_started", ""),
            ev("turn_ended", r#","outcome":"error""#),
        ]);
        let sig = Signals::doing("reading lib.rs");
        let job = |t: &Turns, age: i64, live| to_job(&m, t, dir, now - age, live, &sig, now);

        assert_eq!(job(&working, 2, Some(true)).stage(), AgentStage::Working);
        assert_eq!(job(&working, 2, Some(true)).doing(), "reading lib.rs");
        assert_eq!(job(&asking, 30, Some(true)).stage(), AgentStage::NeedsYou);
        assert_eq!(
            job(&asking, 30, Some(true)).doing(),
            "needs: approve run_terminal_command"
        );
        // A permission asked a moment ago is usually auto-approved: not yet "needs you".
        assert_eq!(job(&asking, 1, Some(true)).stage(), AgentStage::Working);
        assert_eq!(
            job(&working, 3_000, Some(false)).stage(),
            AgentStage::Stopped
        );
        assert_eq!(job(&done, 5, Some(true)).stage(), AgentStage::Idle);
        let d = job(&done, 5, Some(false));
        assert_eq!(d.stage(), AgentStage::Done);
        assert_eq!(d.doing(), "Local Supabase 0.2.0: Docker stack, no account");
        assert_eq!(job(&failed, 5, Some(false)).stage(), AgentStage::Failed);
        // Open, but its last turn died: waiting on you.
        let died = job(&failed, 5, Some(true));
        assert_eq!(died.stage(), AgentStage::NeedsYou);
        assert_eq!(died.doing(), "needs: turn ended (error) — waiting for you");
        // Open, finished on a question.
        let asks = Signals {
            final_text: "Plan ready.\nShould I start on step 1?".into(),
            ..Default::default()
        };
        let j = to_job(&m, &done, dir, now - 5, Some(true), &asks, now);
        assert_eq!(j.stage(), AgentStage::NeedsYou);
        assert_eq!(j.doing(), "needs: Should I start on step 1?");
        // Closed: nobody to answer, so just done.
        assert_eq!(
            to_job(&m, &done, dir, now - 5, Some(false), &asks, now).stage(),
            AgentStage::Done
        );
        // Mid-turn, but the model call gave up (spending limit).
        let stuck = Signals {
            stuck: Some("You have run out of credits".into()),
            ..Default::default()
        };
        let j = to_job(&m, &working, dir, now - 30, Some(true), &stuck, now);
        assert_eq!(j.stage(), AgentStage::NeedsYou);
        assert_eq!(j.doing(), "needs: You have run out of credits");
        // A goal that paused itself.
        let mut paused = done.clone();
        paused.goal_paused = Some("no progress".into());
        let j = to_job(
            &m,
            &paused,
            dir,
            now - 5,
            Some(true),
            &Signals::default(),
            now,
        );
        assert_eq!(j.doing(), "needs: goal paused (no progress)");

        let j = job(&working, 2, Some(true));
        assert_eq!(j.tool, Tool::Grok);
        assert_eq!(j.name, "Supabase");
        assert_eq!(j.model, "grok-4.7");
        assert_eq!(j.live_cwd.as_deref(), Some("/r/.grok/worktrees/r/plug"));
        assert_eq!(
            j.transcript.as_deref(),
            Some("/h/sessions/g/s/updates.jsonl")
        );
    }

    #[test]
    fn activity_prefers_what_it_said_then_tools_then_the_request() {
        let say = [
            upd("user_message_chunk", &text("Look at the plugin")),
            upd("agent_thought_chunk", &text("I will examine ")),
            upd("agent_thought_chunk", &text("the reconnect logic.")),
            upd("hook_execution", r#","event_name":"x""#),
        ]
        .join("\n");
        assert_eq!(
            current_activity(&say),
            "I will examine the reconnect logic."
        );
        let tool = format!(
            "{say}\n{}",
            upd("tool_call", r#","title":"Execute `cargo test`""#)
        );
        assert_eq!(current_activity(&tool), "running Execute `cargo test`");
        let asked = upd("user_message_chunk", &text("Look at the plugin"));
        assert_eq!(current_activity(&asked), "asked: Look at the plugin");
        assert_eq!(current_activity("half a line {\"par"), "");
        // Finished with no turn summary: its last words, not its thoughts or tools.
        let ended = [
            upd("agent_message_chunk", &text("Both checkouts are ")),
            upd("agent_message_chunk", &text("clean on main.")),
            upd("agent_thought_chunk", &text("done")),
            upd("tool_call", r#","title":"git status""#),
        ]
        .join("\n");
        assert_eq!(last_said(&ended), "Both checkouts are clean on main.");
        assert_eq!(last_said(""), "");
    }

    #[test]
    fn touched_paths_come_from_tool_arguments_and_commands() {
        let t = [
            upd("tool_call", r#","title":"run_terminal_command","rawInput":{"command":"git worktree add ../r-local origin/main && cd ../r-local && cargo check"}"#),
            upd("tool_call", r#","title":"read_file","rawInput":{"target_file":"/dev/r-local/src/lib.rs","limit":40}"#),
            upd("tool_call_update", r#","title":"Read","rawInput":{"target_file":"/dev/r-local/src/IGNORED.rs"}"#),
            upd("tool_call", r#","title":"search_replace","rawInput":{"file_path":"/dev/r-local/src/main.rs","old_string":"/not/a/path\nreally"}"#),
        ]
        .join("\n");
        assert_eq!(
            touched_paths(&t, "/dev/r"),
            vec![
                "/dev/r-local",
                "/dev/r-local/src/lib.rs",
                "/dev/r-local/src/main.rs"
            ]
        );
    }

    #[test]
    fn a_retry_that_gave_up_leaves_it_stuck_until_something_else_happens() {
        let gave_up = upd(
            "retry_state",
            r#","type":"failed","message":"API error (status 402 Payment Required): team:spending-limit: You have run out of credits""#,
        );
        let retrying = upd(
            "retry_state",
            r#","type":"retrying","attempt":2,"reason":"API error: model at capacity""#,
        );
        let all = steps(&format!("{retrying}\n{gave_up}"));
        assert_eq!(
            stuck_on(&all).as_deref(),
            Some("You have run out of credits")
        );
        assert_eq!(current_activity(&retrying), "retrying: model at capacity");
        // It recovered: a message came after the failure.
        let later = format!("{gave_up}\n{}", upd("agent_message_chunk", &text("Back.")));
        assert_eq!(stuck_on(&steps(&later)), None);
        // A goal paused by you isn't "waiting on you"; one paused by the planner is.
        let t = turns(&[ev("goal_auto_paused", r#","reason":"user""#)]);
        assert_eq!(t.goal_paused, None);
        let t = turns(&[ev("goal_auto_paused", r#","reason":"no_progress""#)]);
        assert_eq!(t.goal_paused.as_deref(), Some("no progress"));
        let t = turns(&[
            ev("goal_auto_paused", r#","reason":"planner""#),
            ev("turn_started", ""),
        ]);
        assert_eq!(t.goal_paused, None);
    }

    #[test]
    fn active_sessions_need_a_live_pid() {
        let json = r#"[{"session_id":"a","pid":1},{"session_id":"b","pid":2},{"session_id":"c"}]"#;
        let live = parse_active(json, &|pid| pid == 1);
        assert!(live.contains("a") && !live.contains("b") && live.contains("c"));
        assert!(parse_active("not json", &|_| true).is_empty());
    }

    #[test]
    fn timeline_merges_streamed_chunks() {
        let t = [
            upd("user_message_chunk", &text("Move the tab")),
            upd("agent_thought_chunk", &text("thinking")),
            upd("agent_message_chunk", &text("I'll look at ")),
            upd("agent_message_chunk", &text("the windows.")),
            upd("tool_call", r#","title":"run_terminal_command""#),
            upd("turn_completed", r#","stop_reason":"end_turn""#),
        ]
        .join("\n");
        let got: Vec<(String, String)> = parse_timeline(&t, 50)
            .into_iter()
            .map(|e| (e.state, e.detail))
            .collect();
        let want = [
            ("you", "Move the tab"),
            ("grok", "I'll look at the windows."),
            ("tool", "run_terminal_command"),
            ("done", "turn finished (end_turn)"),
        ];
        assert_eq!(got.len(), want.len(), "{got:?}");
        for ((s, d), (ws, wd)) in got.iter().zip(want) {
            assert_eq!((s.as_str(), d.as_str()), (ws, wd));
        }
    }

    /// End to end against a fake `~/.grok`.
    #[test]
    fn gathers_sessions_from_a_grok_home() {
        use std::io::Write;
        let home = std::env::temp_dir().join(format!("cockpit-grok-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let group = home.join("sessions/%2Fr");
        let mk = |id: &str, summary: &str, events: &[String]| {
            let d = group.join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("summary.json"), summary).unwrap();
            std::fs::write(d.join("events.jsonl"), events.join("\n") + "\n").unwrap();
            d
        };
        let main = mk(
            "01a25880-54d4-71d1-aa25-6c23153a55e7",
            SUMMARY,
            &[ev("turn_started", "")],
        );
        std::fs::write(
            main.join("updates.jsonl"),
            upd("agent_message_chunk", &text("Reading plugins.rs")) + "\n",
        )
        .unwrap();
        // A sub-agent fork, and a tab that was opened but never used.
        mk(
            "child",
            r#"{"info":{"id":"child","cwd":"/r"},"session_kind":"subagent_fork","parent_session_id":"p"}"#,
            &[ev("turn_started", "")],
        );
        mk(
            "fresh",
            r#"{"info":{"id":"fresh","cwd":"/r"}}"#,
            &[ev("mcp_init_completed", "")],
        );

        let now = chrono::Utc::now().timestamp();
        let live: HashSet<String> = ["01a25880-54d4-71d1-aa25-6c23153a55e7".to_string()].into();
        let jobs = gather_in(&home, Some(&live), now);
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        assert_eq!(jobs[0].stage(), AgentStage::Working);
        assert_eq!(jobs[0].doing(), "Reading plugins.rs");

        // The turn ends: only the new bytes are read.
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(main.join("events.jsonl"))
            .unwrap();
        writeln!(f, "{}", ev("turn_ended", r#","outcome":"completed""#)).unwrap();
        let jobs = gather_in(&home, Some(&live), now);
        assert_eq!(jobs[0].stage(), AgentStage::Idle);
        assert_eq!(
            jobs[0].doing(),
            "Local Supabase 0.2.0: Docker stack, no account"
        );
        assert_eq!(
            gather_in(&home, Some(&HashSet::new()), now)[0].stage(),
            AgentStage::Done
        );
        // Aged out unless open.
        let later = now + RECENT_SECS + 86_400;
        assert!(gather_in(&home, Some(&HashSet::new()), later).is_empty());

        assert_eq!(
            read_timeline(&main.join("updates.jsonl").to_string_lossy(), 10).len(),
            1
        );
        let _ = std::fs::remove_dir_all(&home);
    }
}
