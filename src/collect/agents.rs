//! Live session status from the Claude Code CLI: `claude agents --json`.
//!
//! This is the interface Anthropic documents for reading session state from
//! another program. It adds what `~/.claude/jobs/*/state.json` can't tell us:
//! which sessions have a running process and what it's doing (`busy` /
//! `waiting` / `idle`), the directory that process is really in, and the
//! interactive sessions that have no job directory at all.
//!
//! Strictly best-effort and read-only: no `claude` on `PATH`, a slow CLI, or
//! unparseable output all just mean "no live info".

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

/// One session as reported by `claude agents --json`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveSession {
    /// Short job id (background sessions only) — the `~/.claude/jobs/<id>` name.
    pub id: Option<String>,
    pub session_id: Option<String>,
    pub name: Option<String>,
    pub cwd: String,
    /// `interactive` or `background`.
    pub kind: String,
    /// Epoch seconds.
    pub started_at: Option<i64>,
    /// Present while the session's process is alive.
    pub pid: Option<u64>,
    /// `busy` / `waiting` / `idle` — present while the process is alive.
    pub status: Option<String>,
    /// Why a `waiting` session is waiting (`permission prompt`, `input needed`, …).
    pub waiting_for: Option<String>,
    /// Model id from the session transcript. Filled by [`gather_live`] for
    /// interactive sessions only (background jobs resolve theirs in `jobs.rs`).
    pub model: Option<String>,
}

/// Parse the JSON array printed by `claude agents --json` (empty on any error).
pub fn parse_agents_json(s: &str) -> Vec<LiveSession> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(s) else {
        return vec![];
    };
    items
        .iter()
        .map(|v| {
            let opt = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
            LiveSession {
                id: opt("id"),
                session_id: opt("sessionId"),
                name: opt("name"),
                cwd: opt("cwd").unwrap_or_default(),
                kind: opt("kind").unwrap_or_default(),
                // The CLI reports Unix milliseconds.
                started_at: v
                    .get("startedAt")
                    .and_then(|x| x.as_i64())
                    .map(|ms| ms / 1000),
                pid: v.get("pid").and_then(|x| x.as_u64()),
                status: opt("status"),
                waiting_for: opt("waitingFor"),
                model: None,
            }
        })
        .collect()
}

/// Set once `claude` turns out not to be runnable, so we stop trying.
static UNAVAILABLE: AtomicBool = AtomicBool::new(false);

/// Ask the CLI for every live session. Returns an empty list when `claude`
/// isn't installed, fails, or takes longer than a couple of seconds.
pub fn gather_live() -> Vec<LiveSession> {
    if UNAVAILABLE.load(Ordering::Relaxed) {
        return vec![];
    }
    let child = Command::new("claude")
        .args(["agents", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(_) => {
            UNAVAILABLE.store(true, Ordering::Relaxed);
            return vec![];
        }
    };
    // Drain stdout on a helper thread so a large listing can't fill the pipe
    // and deadlock against our wait loop.
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(out) = stdout.as_mut() {
            let _ = out.read_to_string(&mut buf);
        }
        buf
    });
    let deadline = Instant::now() + Duration::from_secs(3);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let out = reader.join().unwrap_or_default();
    if !ok {
        return vec![];
    }
    let mut live = parse_agents_json(&out);
    if let Some(home) = crate::util::claude_home() {
        for l in live.iter_mut().filter(|l| l.kind == "interactive") {
            l.model = l
                .session_id
                .as_deref()
                .and_then(|id| super::model::session_transcript(&home, &l.cwd, id))
                .and_then(|p| super::model::transcript_model(&p));
        }
    }
    live
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"[
      {"pid":15179,"id":"fccf0260","cwd":"/r/.claude/worktrees/remote","kind":"background",
       "startedAt":1796718899692,"sessionId":"fccf0260-b706","name":"PhoneConnection",
       "status":"waiting","waitingFor":"permission prompt","state":"blocked"},
      {"id":"ba73f1ee","cwd":"/r","kind":"background","startedAt":1796702375362,"state":"working"},
      {"pid":29216,"cwd":"/r","kind":"interactive","startedAt":1796769257270,
       "sessionId":"c9cd1f85","name":"cockpit-f8","status":"busy"}
    ]"#;

    #[test]
    fn parses_live_sessions() {
        let v = parse_agents_json(SAMPLE);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].id.as_deref(), Some("fccf0260"));
        assert_eq!(v[0].pid, Some(15179));
        assert_eq!(v[0].waiting_for.as_deref(), Some("permission prompt"));
        assert_eq!(v[0].started_at, Some(1_796_718_899)); // ms -> s
                                                          // A session whose process has exited carries no pid/status.
        assert_eq!((v[1].pid, v[1].status.clone()), (None, None));
        // Interactive sessions have no job id.
        assert_eq!(v[2].kind, "interactive");
        assert!(v[2].id.is_none());
    }

    #[test]
    fn tolerates_garbage() {
        assert!(parse_agents_json("").is_empty());
        assert!(parse_agents_json("{\"not\":\"an array\"}").is_empty());
        assert!(parse_agents_json("Error: unknown command").is_empty());
    }
}
