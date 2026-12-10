//! OpenAI Codex CLI sessions, as agents in the same Jobs table.
//!
//! Codex writes one append-only "rollout" file per session:
//! `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl`. It records where
//! the session runs (`session_meta`, then a `turn_context` per turn with the
//! current `cwd` and `model`), and brackets each turn with `task_started` /
//! `task_complete` (or `turn_aborted`). That is enough to say, for every
//! session: which worktree, which model, working or finished, and when it last
//! did anything. Thread names come from `~/.codex/session_index.jsonl`.
//!
//! Whether a session is still *open* is the one thing the file can't say, so we
//! ask `lsof` which rollouts a `codex` process holds open.
//!
//! Read-only and best-effort like every collector: no Codex install, no
//! sessions, or no `lsof` just means fewer (or no) Codex rows.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::jobs::{iso_to_epoch, Job, JobEvent, Tool};

/// Closed sessions are listed for this long after they last did anything.
/// (Open sessions are always listed.)
const RECENT_SECS: i64 = 7 * 86_400;
/// How often `lsof` is asked which sessions are open.
const LIVE_TTL: Duration = Duration::from_secs(6);
/// On the first look at a very large rollout, only this much of its tail is
/// parsed (plus the first line, which holds the session's identity).
const FIRST_READ_CAP: u64 = 16 * 1024 * 1024;
/// Tail of the rollout parsed for the drill-in timeline.
const TIMELINE_TAIL: u64 = 512 * 1024;

/// `$CODEX_HOME`, else `~/.codex`.
pub fn codex_home() -> Option<PathBuf> {
    match std::env::var_os("CODEX_HOME") {
        Some(h) if !h.is_empty() => Some(PathBuf::from(h)),
        _ => dirs::home_dir().map(|h| h.join(".codex")),
    }
}

/// Everything the Jobs row needs, folded out of a rollout line by line.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Summary {
    pub id: String,
    /// Directory the session was started in.
    pub origin_cwd: String,
    /// Directory of the most recent turn.
    pub cwd: String,
    pub created_at: Option<i64>,
    /// A thread spawned by another Codex session, not one you started.
    pub subagent: bool,
    /// What started it: `codex-tui`, `codex_exec`, an app embedding Codex, …
    pub originator: String,
    pub model: String,
    pub effort: String,
    /// A turn has started and not yet finished.
    pub turn_open: bool,
    pub turns: u32,
    /// The agent's latest message (progress commentary or the final answer).
    pub last_agent: String,
    pub first_user: String,
    pub last_user: String,
    /// How the last finished turn ended: its final message, or `interrupted`.
    pub outcome: String,
    pub tokens: u64,
    /// Paths its recent tool calls referred to, oldest first.
    pub touched: Vec<String>,
    /// The end of the latest agent message (for spotting a question to you).
    pub final_text: String,
    /// An approval Codex is waiting on (command / patch / input request).
    pub approval: Option<String>,
    /// The last turn was aborted (interrupted, errored) rather than finished.
    pub aborted: bool,
    /// PRs it linked in its messages.
    pub prs: Vec<String>,
}

/// First non-empty line of `text`, bounded so a huge message can't bloat a row.
fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .chars()
        .take(300)
        .collect()
}

/// Concatenated text of a message's `content` array (`[{type, text}, …]`).
fn content_text(content: Option<&Value>) -> String {
    content
        .and_then(|c| c.as_array())
        .map(|parts| {
            parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default()
}

/// The last `n` characters of `text`.
fn tail_chars(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

/// What a rollout line means for the timeline / summary, if anything.
enum Event {
    User(String),
    Agent(String),
    Started,
    Complete(String),
    Aborted(String),
}

fn str_at<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

/// Cheap test for "this line can matter", so multi-megabyte tool outputs are
/// never handed to the JSON parser.
fn worth_parsing(line: &str) -> bool {
    line.contains("\"event_msg\"")
        || line.contains("\"turn_context\"")
        || line.contains("\"session_meta\"")
        || (line.contains("\"response_item\"") && line.contains("\"role\":\"assistant\""))
        // Tool calls, for the paths they touch (not their `_output`s, which are
        // large and quote paths the agent merely saw).
        || line.contains("\"custom_tool_call\"")
        || line.contains("\"function_call\"")
}

fn event_of(v: &Value) -> Option<Event> {
    let p = v.get("payload")?;
    match (str_at(v, "type"), str_at(p, "type")) {
        ("event_msg", "user_message") => Some(Event::User(str_at(p, "message").to_string())),
        ("event_msg", "agent_message") => Some(Event::Agent(str_at(p, "message").to_string())),
        ("event_msg", "item_completed") => {
            let item = p.get("item")?;
            (str_at(item, "type") == "AgentMessage")
                .then(|| Event::Agent(content_text(item.get("content"))))
        }
        ("event_msg", "task_started") => Some(Event::Started),
        ("event_msg", "task_complete") => {
            Some(Event::Complete(str_at(p, "last_agent_message").to_string()))
        }
        ("event_msg", "turn_aborted") => Some(Event::Aborted(str_at(p, "reason").to_string())),
        ("response_item", "message") if str_at(p, "role") == "assistant" => {
            Some(Event::Agent(content_text(p.get("content"))))
        }
        _ => None,
    }
}

/// Fold one rollout line into the summary. Unknown or malformed lines are ignored.
pub fn fold(s: &mut Summary, line: &str) {
    if !worth_parsing(line) {
        return;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return;
    };
    let Some(p) = v.get("payload") else {
        return;
    };
    let set = |dst: &mut String, src: &str| {
        if !src.is_empty() {
            *dst = src.to_string();
        }
    };
    match (str_at(&v, "type"), str_at(p, "type")) {
        // A resumed session appends another `session_meta`; the first one is
        // the session's identity.
        ("session_meta", _) if s.id.is_empty() => {
            s.id = str_at(p, "id").to_string();
            s.origin_cwd = str_at(p, "cwd").to_string();
            s.originator = str_at(p, "originator").to_string();
            set(&mut s.cwd, str_at(p, "cwd"));
            s.created_at = iso_to_epoch(str_at(p, "timestamp"))
                .or_else(|| iso_to_epoch(str_at(&v, "timestamp")));
            s.subagent = str_at(p, "thread_source") == "subagent"
                || p.get("source")
                    .is_some_and(|src| src.get("subagent").is_some());
        }
        ("response_item", "custom_tool_call" | "function_call") => {
            let args = [str_at(p, "input"), str_at(p, "arguments")].concat();
            s.touched.extend(crate::util::paths_in(&args, &s.cwd));
            let excess = s.touched.len().saturating_sub(60);
            s.touched.drain(..excess);
        }
        ("turn_context", _) => {
            set(&mut s.model, str_at(p, "model"));
            set(&mut s.effort, str_at(p, "effort"));
            set(&mut s.cwd, str_at(p, "cwd"));
        }
        ("event_msg", "thread_settings_applied") => {
            if let Some(t) = p.get("thread_settings") {
                set(&mut s.model, str_at(t, "model"));
                set(&mut s.effort, str_at(t, "reasoning_effort"));
                set(&mut s.cwd, str_at(t, "cwd"));
            }
        }
        // Codex asks before running a command / applying a patch when its
        // approval policy says so (`on-request`, `untrusted`).
        ("event_msg", kind)
            if kind.ends_with("approval_request") || kind == "request_user_input" =>
        {
            let what = [
                str_at(p, "reason"),
                str_at(p, "message"),
                str_at(p, "question"),
            ]
            .into_iter()
            .find(|t| !t.is_empty())
            .map(first_line)
            .or_else(|| {
                p.get("command")
                    .and_then(|c| c.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .map(|c| format!("approve `{}`", first_line(&c)))
            })
            .unwrap_or_else(|| kind.replace('_', " "));
            s.approval = Some(what);
        }
        ("event_msg", "token_count") => {
            if let Some(n) = p
                .get("info")
                .and_then(|i| i.get("total_token_usage"))
                .and_then(|u| u.get("total_tokens"))
                .and_then(|n| n.as_u64())
            {
                s.tokens = n;
            }
        }
        _ => match event_of(&v) {
            Some(Event::User(text)) => {
                let line = first_line(&text);
                if s.first_user.is_empty() {
                    s.first_user = line.clone();
                }
                set(&mut s.last_user, &line);
            }
            Some(Event::Agent(text)) => {
                crate::util::merge_prs(&mut s.prs, crate::util::pr_numbers(&text));
                set(&mut s.last_agent, &first_line(&text));
                if !text.trim().is_empty() {
                    s.final_text = tail_chars(&text, 800);
                }
                // The agent is talking again: any approval was answered.
                s.approval = None;
            }
            Some(Event::Started) => {
                s.turn_open = true;
                s.turns += 1;
                s.aborted = false;
                s.approval = None;
                s.final_text.clear();
                // Progress text from the previous turn no longer describes this one.
                s.last_agent.clear();
            }
            Some(Event::Complete(text)) => {
                s.turn_open = false;
                s.approval = None;
                if !text.trim().is_empty() {
                    s.final_text = tail_chars(&text, 800);
                }
                let done = first_line(&text);
                s.outcome = if done.is_empty() {
                    s.last_agent.clone()
                } else {
                    done
                };
            }
            Some(Event::Aborted(reason)) => {
                s.turn_open = false;
                s.aborted = true;
                s.approval = None;
                s.outcome = if reason.is_empty() {
                    "interrupted".to_string()
                } else {
                    reason
                };
            }
            None => {}
        },
    }
}

/// Turn a session summary into a Jobs row.
///
/// `live` is whether a Codex process has the session open (`None` = couldn't
/// tell, e.g. no `lsof`); `mtime` is when the rollout was last written.
pub fn to_job(
    s: &Summary,
    path: &Path,
    mtime: i64,
    live: Option<bool>,
    name: Option<&str>,
    now: i64,
) -> Job {
    let age = now - mtime;
    // A thread you named in the Codex TUI is one of your agents: Codex keeps it
    // in its Command Center ("Inactive") after the app-server unloads the file,
    // so no open file doesn't mean it's finished.
    let kept = s.originator == "codex-tui" && name.is_some_and(|n| !n.trim().is_empty());
    // What it's waiting on you for, if anything (only meaningful while open).
    let question = || super::jobs::question_in(&s.final_text);
    let needs = match (s.turn_open, live) {
        (true, Some(true)) | (true, None) if s.approval.is_some() => s.approval.clone(),
        (false, Some(true)) if s.aborted => Some(format!("turn {} — waiting for you", s.outcome)),
        (false, Some(true)) => question(),
        (false, _) if kept => question(),
        _ => None,
    };
    let state = match (s.turn_open, live) {
        _ if needs.is_some() => "blocked",
        (true, Some(true)) => "working",
        // Mid-turn but nothing has it open: it was killed or crashed. A very
        // recent write wins over `lsof`, which is sampled every few seconds.
        (true, Some(false)) if age > 120 => "stopped",
        (true, None) if age > 900 => "stopped",
        (true, _) => "working",
        (false, Some(true)) => "idle",
        (false, _) if kept => "idle",
        (false, _) => "done",
    };
    let short_id: String =
        s.id.chars()
            .rev()
            .take(8)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
    let name = [name.unwrap_or(""), &s.first_user, &short_id]
        .into_iter()
        .map(str::trim)
        .find(|n| !n.is_empty())
        .unwrap_or("codex")
        .to_string();
    let detail = if state == "working" {
        if s.last_agent.is_empty() && !s.last_user.is_empty() {
            format!("asked: {}", s.last_user)
        } else {
            s.last_agent.clone()
        }
    } else if s.outcome.is_empty() {
        s.last_agent.clone()
    } else {
        s.outcome.clone()
    };
    Job {
        id: format!("codex:{}", s.id),
        name,
        state: state.to_string(),
        tempo: if state == "working" && age <= 60 {
            "active".to_string()
        } else {
            String::new()
        },
        intent: s.first_user.clone(),
        cwd: s.cwd.clone(),
        origin_cwd: s.origin_cwd.clone(),
        // Codex records the directory of every turn, so it's as good as a live
        // process's cwd for placing the session in a worktree.
        live_cwd: (!s.cwd.is_empty()).then(|| s.cwd.clone()),
        created_at: s.created_at,
        updated_at: Some(mtime),
        detail,
        tokens: s.tokens,
        model: s.model.clone(),
        effort: s.effort.clone(),
        session_id: s.id.clone(),
        transcript: Some(path.to_string_lossy().into_owned()),
        tool: Tool::Codex,
        touched: s.touched.clone(),
        needs: needs.unwrap_or_default(),
        prs: s.prs.clone(),
        ..Default::default()
    }
}

/// Newest thread name per session id, from `session_index.jsonl` (later lines
/// are renames, so the last one wins).
pub fn parse_thread_names(index: &str) -> HashMap<String, String> {
    index
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| {
            let name = str_at(&v, "thread_name").trim().to_string();
            (!name.is_empty()).then(|| (str_at(&v, "id").to_string(), name))
        })
        .collect()
}

/// Rollout paths held open by a running Codex process, from `lsof -Fn` output.
pub fn parse_open_rollouts(lsof: &str) -> HashSet<PathBuf> {
    lsof.lines()
        .filter_map(|l| l.strip_prefix('n'))
        .filter(|p| p.ends_with(".jsonl") && p.contains("/rollout-"))
        .map(PathBuf::from)
        .collect()
}

/// Sessions a Codex process currently has open. `None` when `lsof` can't run.
fn open_rollouts() -> Option<HashSet<PathBuf>> {
    type Cached = Option<(Instant, Option<HashSet<PathBuf>>)>;
    static LIVE: Mutex<Cached> = Mutex::new(None);
    let mut cached = LIVE.lock().ok()?;
    if let Some((at, set)) = cached.as_ref() {
        if at.elapsed() < LIVE_TTL {
            return set.clone();
        }
    }
    // `-c codex` matches every process whose command starts with "codex" (the
    // TUI and the app-server that actually owns the file). lsof exits non-zero
    // when there are none, which simply means nothing is open.
    let set = Command::new("lsof")
        .args(["-c", "codex", "-Fn"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .map(|o| parse_open_rollouts(&String::from_utf8_lossy(&o.stdout)));
    *cached = Some((Instant::now(), set.clone()));
    set
}

#[derive(Default)]
struct Scan {
    /// Bytes of the rollout already folded into `summary`.
    offset: u64,
    summary: Summary,
}

fn scans() -> &'static Mutex<HashMap<PathBuf, Scan>> {
    static SCANS: OnceLock<Mutex<HashMap<PathBuf, Scan>>> = OnceLock::new();
    SCANS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Fold whatever was appended to `path` since the last call and return the
/// session's summary so far. A rollout is parsed in full once; after that only
/// the new bytes are read, so polling a busy session every couple of seconds is
/// cheap however long it has been running.
pub fn summarize(path: &Path) -> Option<Summary> {
    let len = std::fs::metadata(path).ok()?.len();
    let mut cache = scans().lock().ok()?;
    let scan = cache.entry(path.to_path_buf()).or_default();
    if len < scan.offset {
        *scan = Scan::default(); // truncated or replaced: start over
    }
    if len > scan.offset {
        let mut f = std::fs::File::open(path).ok()?;
        if scan.offset == 0 && len > FIRST_READ_CAP {
            let mut first = Vec::new();
            BufReader::new(&mut f).read_until(b'\n', &mut first).ok()?;
            fold(&mut scan.summary, &String::from_utf8_lossy(&first));
            // Lands mid-line; that fragment fails to parse and is skipped.
            scan.offset = len - FIRST_READ_CAP;
        }
        f.seek(SeekFrom::Start(scan.offset)).ok()?;
        let mut buf = Vec::new();
        f.take(len - scan.offset).read_to_end(&mut buf).ok()?;
        // Only whole lines: a half-written last line is picked up next time.
        if let Some(end) = buf.iter().rposition(|&b| b == b'\n') {
            for line in buf[..end].split(|&b| b == b'\n') {
                fold(&mut scan.summary, &String::from_utf8_lossy(line));
            }
            scan.offset += end as u64 + 1;
        }
    }
    Some(scan.summary.clone())
}

fn mtime_secs(path: &Path) -> Option<i64> {
    let t = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64)
}

/// Rollouts in the day directories that can hold a recently active session.
/// Day folders use local dates, so a day either side of the UTC range is
/// included; the exact cut is made on each file's mtime afterwards.
fn recent_rollouts(sessions: &Path, now: i64) -> Vec<PathBuf> {
    let Some(today) = chrono::DateTime::from_timestamp(now, 0) else {
        return vec![];
    };
    let days = RECENT_SECS / 86_400;
    (-1..=days + 1)
        .map(|d| {
            let day = today - chrono::Duration::days(d);
            sessions.join(day.format("%Y/%m/%d").to_string())
        })
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "jsonl")
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("rollout-"))
        })
        .collect()
}

/// Codex sessions under `home` as Jobs rows: every open one, plus closed ones
/// that did something within `RECENT_SECS`. Sub-agent threads are folded into
/// the session that spawned them rather than listed on their own.
pub fn gather_in(home: &Path, live: Option<&HashSet<PathBuf>>, now: i64) -> Vec<Job> {
    let names = std::fs::read_to_string(home.join("session_index.jsonl"))
        .map(|s| parse_thread_names(&s))
        .unwrap_or_default();
    let mut paths: HashSet<PathBuf> = recent_rollouts(&home.join("sessions"), now)
        .into_iter()
        .collect();
    // A session opened long ago and still running lives in an old day folder.
    paths.extend(live.into_iter().flatten().cloned());

    let mut out = Vec::new();
    for path in &paths {
        let Some(mtime) = mtime_secs(path) else {
            continue;
        };
        let is_live = live.map(|l| l.contains(path));
        if is_live != Some(true) && now - mtime > RECENT_SECS {
            continue;
        }
        let Some(s) = summarize(path) else {
            continue;
        };
        // No identity, a sub-agent, or a session nothing was ever asked of.
        // A name or an agent message counts: in a very large rollout the turn
        // starts can all be older than the part that gets read.
        let unused = s.turns == 0
            && s.first_user.is_empty()
            && s.last_agent.is_empty()
            && !names.contains_key(&s.id);
        if s.id.is_empty() || s.subagent || unused {
            continue;
        }
        let mut job = to_job(
            &s,
            path,
            mtime,
            is_live,
            names.get(&s.id).map(String::as_str),
            now,
        );
        job.touched = crate::util::checkouts_of(&job.touched);
        out.push(job);
    }
    // Forget sessions that have gone (archived, deleted, aged out).
    if let Ok(mut cache) = scans().lock() {
        cache.retain(|p, _| paths.contains(p) || !p.starts_with(home));
    }
    out
}

/// Every Codex session worth showing (empty when Codex isn't installed).
pub fn gather_codex() -> Vec<Job> {
    let Some(home) = codex_home() else {
        return vec![];
    };
    if !home.join("sessions").is_dir() {
        return vec![];
    }
    let live = open_rollouts();
    gather_in(&home, live.as_ref(), chrono::Utc::now().timestamp())
}

/// The session's conversation as timeline events (newest `tail`), for the Jobs
/// drill-in: what you asked, what it said, and where each turn ended.
pub fn parse_timeline(text: &str, tail: usize) -> Vec<JobEvent> {
    let mut out: Vec<JobEvent> = Vec::new();
    for line in text.lines().filter(|l| worth_parsing(l)) {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let (state, detail) = match event_of(&v) {
            Some(Event::User(t)) => ("you", first_line(&t)),
            Some(Event::Agent(t)) => ("codex", first_line(&t)),
            Some(Event::Complete(_)) => ("done", "turn finished".to_string()),
            Some(Event::Aborted(r)) => ("stopped", format!("turn {r}")),
            Some(Event::Started) | None => continue,
        };
        // The same message is logged in more than one shape; show it once.
        if detail.is_empty() || out.last().is_some_and(|e| e.detail == detail) {
            continue;
        }
        out.push(JobEvent {
            at: iso_to_epoch(str_at(&v, "timestamp")).unwrap_or(0),
            state: state.to_string(),
            detail,
            text: String::new(),
        });
    }
    let skip = out.len().saturating_sub(tail);
    out.split_off(skip)
}

/// Read the newest `tail` timeline events from a rollout (empty on IO failure).
pub fn read_timeline(path: &str, tail: usize) -> Vec<JobEvent> {
    let read = || {
        let mut f = std::fs::File::open(path).ok()?;
        let len = f.metadata().ok()?.len();
        f.seek(SeekFrom::Start(len.saturating_sub(TIMELINE_TAIL)))
            .ok()?;
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).ok()?;
        Some(String::from_utf8_lossy(&buf).into_owned())
    };
    read().map(|t| parse_timeline(&t, tail)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collect::jobs::AgentStage;

    const META: &str = r#"{"timestamp":"2026-12-09T00:57:23.638Z","type":"session_meta","payload":{"id":"01a2584b-2ba3","timestamp":"2026-12-09T00:54:11.300Z","cwd":"/r","originator":"codex-tui","source":"vscode","thread_source":"user","git":{"branch":"main"}}}"#;
    const SUB_META: &str = r#"{"type":"session_meta","payload":{"id":"sub-1","cwd":"/r","source":{"subagent":{"thread_spawn":{"parent_thread_id":"01a2584b-2ba3"}}},"thread_source":"subagent","agent_nickname":"Kepler"}}"#;

    #[test]
    fn a_named_tui_thread_stays_listed_as_idle_after_codex_unloads_it() {
        let mut s = Summary::default();
        fold(&mut s, META);
        fold(
            &mut s,
            r#"{"type":"event_msg","payload":{"type":"task_started"}}"#,
        );
        fold(
            &mut s,
            r#"{"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"Blocked awaiting integration."}}"#,
        );
        let job = |s: &Summary, name| to_job(s, Path::new("/x"), 0, Some(false), name, 50_000);
        assert_eq!(job(&s, Some("CodeScanningSecurity")).state, "idle");
        // Unnamed, or run by something other than the TUI: closed means done.
        assert_eq!(job(&s, None).state, "done");
        s.originator = "codex_exec".into();
        assert_eq!(job(&s, Some("probe")).state, "done");
    }

    #[test]
    fn a_named_thread_with_no_turn_start_in_view_is_still_listed() {
        let home = std::env::temp_dir().join(format!("cockpit-codex-big-{}", std::process::id()));
        let now = chrono::Utc::now();
        let day = home
            .join("sessions")
            .join(now.format("%Y/%m/%d").to_string());
        std::fs::create_dir_all(&day).unwrap();
        // Only the identity line survives; the turns were beyond the read cap.
        std::fs::write(day.join("rollout-big.jsonl"), format!("{META}\n")).unwrap();
        assert!(gather_in(&home, None, now.timestamp()).is_empty());
        std::fs::write(
            home.join("session_index.jsonl"),
            r#"{"id":"01a2584b-2ba3","thread_name":"VoiceIN/OUT"}"#,
        )
        .unwrap();
        let jobs = gather_in(&home, None, now.timestamp());
        std::fs::remove_dir_all(&home).ok();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].name, "VoiceIN/OUT");
    }

    fn turn_ctx(cwd: &str, model: &str) -> String {
        format!(
            r#"{{"type":"turn_context","payload":{{"cwd":"{cwd}","model":"{model}","effort":"xhigh"}}}}"#
        )
    }
    fn ev(body: &str) -> String {
        format!(r#"{{"timestamp":"2026-12-09T01:00:00.000Z","type":"event_msg","payload":{body}}}"#)
    }
    fn said(text: &str) -> String {
        format!(
            r#"{{"type":"response_item","payload":{{"type":"message","role":"assistant","phase":"commentary","content":[{{"type":"output_text","text":"{text}"}}]}}}}"#
        )
    }

    fn summary(lines: &[String]) -> Summary {
        let mut s = Summary::default();
        for l in lines {
            fold(&mut s, l);
        }
        s
    }

    fn working_session() -> Vec<String> {
        vec![
            META.to_string(),
            ev(r#"{"type":"task_started","turn_id":"t1"}"#),
            turn_ctx("/r/.claude/worktrees/parity", "gpt-6-astra"),
            ev(r#"{"type":"user_message","message":"Inspect the parity worktree\nand report"}"#),
            // Noise that must not be mistaken for anything.
            r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"\"event_msg\" task_complete"}]}}"#.to_string(),
            r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","output":"x"}}"#.to_string(),
            said("Reading the plans and commits."),
            ev(r#"{"type":"token_count","info":{"total_token_usage":{"total_tokens":433299}}}"#),
        ]
    }

    #[test]
    fn folds_identity_place_model_and_an_open_turn() {
        let s = summary(&working_session());
        assert_eq!(s.id, "01a2584b-2ba3");
        assert_eq!(s.origin_cwd, "/r");
        assert_eq!(s.cwd, "/r/.claude/worktrees/parity"); // the turn moved it
        assert_eq!(s.model, "gpt-6-astra");
        assert_eq!(s.effort, "xhigh");
        assert!(s.turn_open && s.turns == 1 && !s.subagent);
        assert_eq!(s.first_user, "Inspect the parity worktree");
        assert_eq!(s.last_agent, "Reading the plans and commits.");
        assert_eq!(s.tokens, 433_299);
        assert!(s.created_at.is_some());
    }

    #[test]
    fn tool_calls_record_the_paths_they_touch() {
        let call = r#"{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","input":"tools.exec_command({cmd:\"cd /h/.codex/worktrees/ed94/r && cargo test\", workdir:\"/h/.codex/worktrees/ed94/r\"})"}}"#;
        let out = r#"{"type":"response_item","payload":{"type":"custom_tool_call_output","output":"/elsewhere/seen.rs"}}"#;
        let fc = r#"{"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"cat\",\"/r/README.md\"]}"}}"#;
        let s = summary(&[
            META.to_string(),
            call.to_string(),
            out.to_string(),
            fc.to_string(),
        ]);
        assert_eq!(
            s.touched,
            vec![
                "/h/.codex/worktrees/ed94/r",
                "/h/.codex/worktrees/ed94/r",
                "/r/README.md"
            ]
        );
    }

    #[test]
    fn a_finished_turn_keeps_its_final_message() {
        let mut lines = working_session();
        lines.push(ev(
            r#"{"type":"task_complete","last_agent_message":"\n**Done.** Parity is at 80%.\nDetails follow"}"#,
        ));
        let s = summary(&lines);
        assert!(!s.turn_open);
        assert_eq!(s.outcome, "**Done.** Parity is at 80%.");

        lines.push(ev(r#"{"type":"task_started","turn_id":"t2"}"#));
        lines.push(ev(r#"{"type":"turn_aborted","reason":"interrupted"}"#));
        let s = summary(&lines);
        assert!(!s.turn_open && s.turns == 2);
        assert_eq!(s.outcome, "interrupted");
    }

    #[test]
    fn approval_requests_are_tracked_until_answered() {
        let mut lines = working_session();
        lines.push(ev(
            r#"{"type":"exec_approval_request","command":["git","push"],"reason":""}"#,
        ));
        let s = summary(&lines);
        assert_eq!(s.approval.as_deref(), Some("approve `git push`"));
        lines.push(said("Pushed."));
        assert_eq!(summary(&lines).approval, None);
        // The final message is kept for question spotting.
        lines.push(ev(
            r#"{"type":"task_complete","last_agent_message":"Done.\nShould I tag a release?"}"#,
        ));
        assert!(summary(&lines)
            .final_text
            .ends_with("Should I tag a release?"));
        lines.push(said("Opened https://github.com/o/r/pull/77 for review."));
        assert_eq!(summary(&lines).prs, vec!["77"]);
    }

    #[test]
    fn older_event_shapes_and_settings_changes_are_understood() {
        let s = summary(&[
            META.to_string(),
            ev(
                r#"{"type":"thread_settings_applied","thread_settings":{"model":"gpt-6","reasoning_effort":"high","cwd":"/r/x"}}"#,
            ),
            ev(r#"{"type":"agent_message","message":"old style message"}"#),
        ]);
        assert_eq!(
            (s.model.as_str(), s.effort.as_str(), s.cwd.as_str()),
            ("gpt-6", "high", "/r/x")
        );
        assert_eq!(s.last_agent, "old style message");
        let s = summary(&[ev(
            r#"{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"new style"}]}}"#,
        )]);
        assert_eq!(s.last_agent, "new style");
        // A resume's second session_meta doesn't rename the session.
        let s = summary(&[META.to_string(), SUB_META.to_string()]);
        assert_eq!(s.id, "01a2584b-2ba3");
        assert!(!s.subagent);
        assert!(summary(&[SUB_META.to_string()]).subagent);
    }

    #[test]
    fn stage_comes_from_the_turn_and_whether_the_session_is_open() {
        let now = 10_000;
        let p = Path::new("/h/sessions/rollout-x.jsonl");
        let working = summary(&working_session());
        let mut finished = working.clone();
        finished.turn_open = false;
        finished.outcome = "all done".into();
        let stage = |s: &Summary, age: i64, live| to_job(s, p, now - age, live, None, now).stage();

        assert_eq!(stage(&working, 5, Some(true)), AgentStage::Working);
        // Thinking for a long time with the session open is still working.
        assert_eq!(stage(&working, 3_000, Some(true)), AgentStage::Working);
        // Mid-turn but closed: killed. (A write seconds ago beats a stale lsof.)
        assert_eq!(stage(&working, 3_000, Some(false)), AgentStage::Stopped);
        assert_eq!(stage(&working, 30, Some(false)), AgentStage::Working);
        // No lsof: go by how recently it wrote.
        assert_eq!(stage(&working, 300, None), AgentStage::Working);
        assert_eq!(stage(&working, 3_000, None), AgentStage::Stopped);
        // Turn finished: waiting at its prompt if open, otherwise done.
        assert_eq!(stage(&finished, 5, Some(true)), AgentStage::Idle);
        // ...unless it ended by asking you something, or was cut off.
        let mut asking = finished.clone();
        asking.final_text = "Fixed it.\nWant me to open the PR now?".into();
        let j = to_job(&asking, p, now - 5, Some(true), None, now);
        assert_eq!(j.stage(), AgentStage::NeedsYou);
        assert_eq!(j.doing(), "needs: Want me to open the PR now?");
        assert_eq!(stage(&asking, 5, Some(false)), AgentStage::Done); // closed: nobody to answer
        let mut cut = finished.clone();
        cut.aborted = true;
        cut.outcome = "interrupted".into();
        assert_eq!(stage(&cut, 5, Some(true)), AgentStage::NeedsYou);
        // An approval prompt mid-turn.
        let mut approval = working.clone();
        approval.approval = Some("approve `git push`".into());
        let j = to_job(&approval, p, now - 5, Some(true), None, now);
        assert_eq!(j.stage(), AgentStage::NeedsYou);
        assert_eq!(j.doing(), "needs: approve `git push`");
        assert_eq!(stage(&finished, 5, Some(false)), AgentStage::Done);
        assert_eq!(stage(&finished, 5, None), AgentStage::Done);
    }

    #[test]
    fn the_row_says_who_where_which_model_and_what() {
        let p = Path::new("/h/sessions/rollout-x.jsonl");
        let s = summary(&working_session());
        let j = to_job(&s, p, 990, Some(true), Some("Parity check"), 1_000);
        assert_eq!(j.tool, Tool::Codex);
        assert_eq!(j.id, "codex:01a2584b-2ba3");
        assert_eq!(j.name, "Parity check");
        assert_eq!(j.model, "gpt-6-astra");
        assert_eq!(j.live_cwd.as_deref(), Some("/r/.claude/worktrees/parity"));
        assert_eq!(j.origin_cwd, "/r");
        assert_eq!(j.doing(), "Reading the plans and commits.");
        assert_eq!(j.tempo, "active");
        assert_eq!(j.updated_at, Some(990));
        assert_eq!(j.transcript.as_deref(), Some("/h/sessions/rollout-x.jsonl"));

        // Unnamed thread: fall back to what was asked, then to the id.
        assert_eq!(
            to_job(&s, p, 990, None, None, 1_000).name,
            "Inspect the parity worktree"
        );
        let mut quiet = s.clone();
        quiet.first_user.clear();
        quiet.last_agent.clear();
        assert_eq!(
            to_job(&quiet, p, 990, None, Some(" "), 1_000).name,
            "84b-2ba3" // last 8 characters of the id
        );
        // Nothing said yet this turn: show the request.
        let j = to_job(&quiet, p, 990, Some(true), None, 1_000);
        assert_eq!(j.doing(), "asked: Inspect the parity worktree");
    }

    #[test]
    fn thread_names_take_the_latest_rename() {
        let idx = "{\"id\":\"a\",\"thread_name\":\"First\"}\nnot json\n{\"id\":\"b\",\"thread_name\":\"Other\"}\n{\"id\":\"a\",\"thread_name\":\"OpenCode\"}\n{\"id\":\"c\",\"thread_name\":\"\"}\n";
        let n = parse_thread_names(idx);
        assert_eq!(n.get("a").map(String::as_str), Some("OpenCode"));
        assert_eq!(n.len(), 2);
    }

    #[test]
    fn lsof_output_yields_only_open_rollouts() {
        let out = "p43473\nfcwd\nn/Users/me/repo\nf12\nn/Users/me/.codex/sessions/2026/12/09/rollout-2026-12-09T08-08-13-01a2.jsonl\nf13\nn/Users/me/.codex/history.jsonl\nn/Users/me/.codex/state_5.sqlite\n";
        let open = parse_open_rollouts(out);
        assert_eq!(open.len(), 1);
        assert!(open
            .iter()
            .next()
            .unwrap()
            .ends_with("rollout-2026-12-09T08-08-13-01a2.jsonl"));
        assert!(parse_open_rollouts("").is_empty());
    }

    #[test]
    fn timeline_is_the_conversation_without_duplicates() {
        let mut lines = working_session();
        // The same message again in its second logged shape.
        lines.push(ev(
            r#"{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"Reading the plans and commits."}]}}"#,
        ));
        lines.push(ev(r#"{"type":"task_complete","last_agent_message":"fin"}"#));
        let t = parse_timeline(&lines.join("\n"), 200);
        let got: Vec<(&str, &str)> = t
            .iter()
            .map(|e| (e.state.as_str(), e.detail.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("you", "Inspect the parity worktree"),
                ("codex", "Reading the plans and commits."),
                ("done", "turn finished"),
            ]
        );
        assert_eq!(parse_timeline(&lines.join("\n"), 1).len(), 1);
    }

    /// End to end against a fake `~/.codex`: listing rules, incremental reads.
    #[test]
    fn gathers_sessions_from_a_codex_home() {
        use std::io::Write;
        let now = chrono::Utc::now().timestamp();
        let home = std::env::temp_dir().join(format!("cockpit-codex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let day = home.join(chrono::Utc::now().format("sessions/%Y/%m/%d").to_string());
        std::fs::create_dir_all(&day).unwrap();
        let main = day.join("rollout-2026-12-09T08-08-13-01a2584b-2ba3.jsonl");
        std::fs::write(&main, working_session().join("\n") + "\n").unwrap();
        std::fs::write(day.join("rollout-sub.jsonl"), format!("{SUB_META}\n")).unwrap();
        // Opened but never used.
        std::fs::write(
            day.join("rollout-empty.jsonl"),
            META.replace("01a2584b-2ba3", "empty") + "\n",
        )
        .unwrap();
        std::fs::write(day.join("notes.txt"), "x").unwrap();
        std::fs::write(
            home.join("session_index.jsonl"),
            "{\"id\":\"01a2584b-2ba3\",\"thread_name\":\"Parity check\"}\n",
        )
        .unwrap();

        let live: HashSet<PathBuf> = [main.clone()].into_iter().collect();
        let jobs = gather_in(&home, Some(&live), now);
        assert_eq!(jobs.len(), 1, "{jobs:?}");
        assert_eq!(jobs[0].name, "Parity check");
        assert_eq!(jobs[0].stage(), AgentStage::Working);

        // The turn finishes: only the appended bytes are read, and a
        // half-written line is left for next time.
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&main)
            .unwrap();
        let done = ev(r#"{"type":"task_complete","last_agent_message":"All checked."}"#);
        let (head, rest) = done.split_at(20);
        write!(f, "{head}").unwrap();
        assert_eq!(
            gather_in(&home, Some(&live), now)[0].stage(),
            AgentStage::Working
        );
        writeln!(f, "{rest}").unwrap();
        let jobs = gather_in(&home, Some(&live), now);
        assert_eq!(jobs[0].stage(), AgentStage::Idle);
        assert_eq!(jobs[0].doing(), "All checked.");
        // Unloaded now: a named thread stays one of your agents, idle.
        let closed = HashSet::new();
        assert_eq!(
            gather_in(&home, Some(&closed), now)[0].stage(),
            AgentStage::Idle
        );
        // A week and a bit later it has aged out — unless it's open again.
        let later = now + RECENT_SECS + 3 * 86_400;
        assert!(gather_in(&home, Some(&closed), later).is_empty());
        assert_eq!(gather_in(&home, Some(&live), later).len(), 1);

        assert_eq!(read_timeline(&main.to_string_lossy(), 200).len(), 3);
        let _ = std::fs::remove_dir_all(&home);
    }
}
