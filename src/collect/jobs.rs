//! Claude Code background-job monitoring: ~/.claude/jobs/*/state.json + per-job timeline.jsonl.

use serde_json::Value;

use crate::util::claude_home;

/// What kind of row this is in the Jobs widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JobKind {
    /// A background agent with a `~/.claude/jobs/<id>` directory.
    #[default]
    Background,
    /// An interactive Claude Code session (reported by `claude agents --json`).
    Interactive,
    /// A synthetic "no agent" row standing in for an unowned worktree.
    Orphan,
}

/// Which coding agent a row belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tool {
    /// Claude Code.
    #[default]
    Claude,
    /// OpenAI Codex CLI (see `collect::codex`).
    Codex,
    /// xAI Grok Build, which absorbed Cursor's agent (see `collect::grok`).
    Grok,
}

impl Tool {
    /// Display name, as in the Worktrees "Created in" column.
    pub fn label(self) -> &'static str {
        match self {
            Tool::Claude => "Claude Code",
            Tool::Codex => "Codex",
            Tool::Grok => "Grok Build",
        }
    }
}

/// An agent's stage, normalised from `state.json` + live session status.
/// Declaration order is the Jobs sort order: what needs you comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum AgentStage {
    /// Blocked on you: a question, a permission prompt, a decision.
    NeedsYou,
    Working,
    /// An interactive session sitting at its prompt.
    Idle,
    Failed,
    /// Finished its task.
    #[default]
    Done,
    Stopped,
    /// Not an agent at all — an orphan-worktree row.
    NoAgent,
}

impl AgentStage {
    pub fn label(self) -> &'static str {
        match self {
            AgentStage::NeedsYou => "needs you",
            AgentStage::Working => "working",
            AgentStage::Idle => "idle",
            AgentStage::Failed => "failed",
            AgentStage::Done => "done",
            AgentStage::Stopped => "stopped",
            AgentStage::NoAgent => "no agent",
        }
    }
    /// The agent's run is over (it isn't working and isn't waiting on you).
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            AgentStage::Done | AgentStage::Failed | AgentStage::Stopped
        )
    }
}

/// One agent's snapshot (a background job, an interactive session, or an
/// orphan-worktree placeholder — see [`JobKind`]).
#[derive(Debug, Clone, Default)]
pub struct Job {
    pub id: String,
    pub name: String,
    pub state: String,
    pub tempo: String,
    pub intent: String,
    pub tasks: u32,
    pub queued: u32,
    pub cwd: String,
    pub worktree_path: Option<String>,
    pub worktree_branch: Option<String>,
    pub created_at: Option<i64>,
    pub updated_at: Option<i64>,
    pub kind: JobKind,
    /// One-line "what I'm doing right now" (or the result, once done).
    pub detail: String,
    /// What the agent needs from you when blocked.
    pub needs: String,
    /// Pull-request numbers this agent opened, oldest first.
    pub prs: Vec<String>,
    pub tokens: u64,
    /// Directory the agent was launched from (it may since have moved into a worktree).
    pub origin_cwd: String,
    /// Name of the transcript's project directory (`~/.claude/projects/<this>/…`),
    /// which encodes the directory the session actually runs in.
    pub session_dir: String,
    /// The live process's working directory, when the session is running.
    pub live_cwd: Option<String>,
    /// Live process status from `claude agents --json`: `busy`/`waiting`/`idle`.
    pub live_status: Option<String>,
    /// What a `waiting` session is waiting for (e.g. `permission prompt`).
    pub waiting_for: Option<String>,
    /// The recorded worktree no longer exists on disk (it was removed, usually
    /// after the work merged).
    pub worktree_gone: bool,
    /// Model the agent is on: the full id from its transcript
    /// (`claude-opus-5-5`), else the alias it was launched with (`opus`), else
    /// empty. See `collect::model`.
    pub model: String,
    /// Reasoning effort, where the tool records one (Codex: `xhigh`).
    pub effort: String,
    /// Claude Code, Codex or Grok Build.
    pub tool: Tool,
    /// Paths the agent's recent tool calls touched, oldest first (Codex and
    /// Grok). Places an agent whose session stays rooted in the main checkout
    /// but works in a worktree it `cd`s into. See `collect::link`.
    pub touched: Vec<String>,
    /// Set by `collect::link` when the touched paths say the agent is working in
    /// a checkout outside this repo (another repo, or another repo's worktree).
    pub elsewhere: Option<String>,
    pub session_id: String,
    /// Full path of the session transcript (`linkScanPath`).
    pub transcript: Option<String>,
    /// Worktree-column text, set by `collect::link`: the worktree folder, `main`
    /// for the repo's own checkout, or another repo's folder name.
    pub place: String,
}

impl Job {
    pub fn stage(&self) -> AgentStage {
        if self.kind == JobKind::Orphan {
            return AgentStage::NoAgent;
        }
        // A live process stuck on a prompt needs you whatever state.json says.
        if self.live_status.as_deref() == Some("waiting") {
            return AgentStage::NeedsYou;
        }
        match self.state.as_str() {
            "blocked" => AgentStage::NeedsYou,
            "working" => AgentStage::Working,
            "failed" => AgentStage::Failed,
            "stopped" => AgentStage::Stopped,
            "idle" => AgentStage::Idle,
            _ => AgentStage::Done,
        }
    }

    /// The single most useful sentence about this agent right now.
    pub fn doing(&self) -> String {
        let pick = |opts: &[&str]| {
            opts.iter()
                .find(|s| !s.trim().is_empty())
                .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default()
        };
        match self.stage() {
            AgentStage::NoAgent => "worktree has no agent".to_string(),
            AgentStage::NeedsYou => {
                let waiting = self.waiting_for.as_deref().unwrap_or("");
                let what = pick(&[&self.needs, waiting, &self.detail, &self.intent]);
                if what.is_empty() {
                    "waiting for you".to_string()
                } else {
                    format!("needs: {what}")
                }
            }
            _ => pick(&[&self.detail, &self.intent]),
        }
    }
}

/// If an agent's final message hands the decision back to you, the line that
/// does it. Used for tools that don't record a "blocked" state themselves
/// (Codex, Grok Build): an open session whose last turn ended on a question is
/// waiting on you, not merely idle.
pub fn question_in(text: &str) -> Option<String> {
    let clean = |l: &str| {
        l.trim()
            .trim_start_matches(['-', '*', '>', '#', ' '])
            .trim_end_matches(['*', '_', '`', ' '])
            .to_string()
    };
    let lines: Vec<String> = text.lines().map(clean).filter(|l| !l.is_empty()).collect();
    let last = lines.iter().rev().take(4);
    if let Some(q) = last.clone().find(|l| l.ends_with('?') || l.ends_with("?)")) {
        return Some(q.chars().take(200).collect());
    }
    const ASKS: [&str; 14] = [
        "let me know",
        "should i ",
        "shall i ",
        "do you want",
        "would you like",
        "want me to",
        "your call",
        "please confirm",
        "can you confirm",
        "waiting for you",
        "waiting on you",
        "need you to",
        "needs your",
        "approve",
    ];
    last.into_iter()
        .find(|l| {
            let l = l.to_lowercase();
            ASKS.iter().any(|a| l.contains(a))
        })
        .map(|l| l.chars().take(200).collect())
}

/// One timeline event.
#[derive(Debug, Clone)]
pub struct JobEvent {
    // reserved: per-event timestamps in the job timeline view.
    #[allow(dead_code)]
    pub at: i64,
    pub state: String,
    pub detail: String,
    pub text: String,
}

/// RFC3339 timestamp -> epoch seconds.
pub fn iso_to_epoch(s: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.timestamp())
}

/// Parse a job's `state.json`. Defensive: tolerates missing/optional fields.
pub fn parse_state(id: &str, json: &str) -> Option<Job> {
    let v: Value = serde_json::from_str(json).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let opt = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
    let inflight = v.get("inFlight");
    let num = |k: &str| {
        inflight
            .and_then(|o| o.get(k))
            .and_then(|x| x.as_u64())
            .unwrap_or(0) as u32
    };
    let raw_name = s("name");
    let name = if raw_name.is_empty() {
        id.to_string()
    } else {
        raw_name
    };
    let prs = v
        .get("children")
        .and_then(|c| c.as_array())
        .map(|a| {
            a.iter()
                .filter(|c| c.get("kind").and_then(|k| k.as_str()) == Some("pr"))
                .filter_map(|c| c.get("id").and_then(|i| i.as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    // `.../projects/<encoded cwd>/<session>.jsonl` -> `<encoded cwd>`.
    let session_dir = v
        .get("linkScanPath")
        .and_then(|x| x.as_str())
        .and_then(|p| std::path::Path::new(p).parent())
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // The launch flag is only a fallback: `gather_jobs` prefers the transcript.
    let model = v
        .get("respawnFlags")
        .and_then(|f| f.as_array())
        .and_then(|f| {
            let i = f.iter().position(|x| x.as_str() == Some("--model"))?;
            f.get(i + 1)?.as_str().map(str::to_string)
        })
        .unwrap_or_default();
    Some(Job {
        id: id.to_string(),
        name,
        state: s("state"),
        tempo: s("tempo"),
        intent: s("intent"),
        tasks: num("tasks"),
        queued: num("queued"),
        cwd: s("cwd"),
        worktree_path: opt("worktreePath"),
        worktree_branch: opt("worktreeBranch"),
        created_at: v
            .get("createdAt")
            .and_then(|x| x.as_str())
            .and_then(iso_to_epoch),
        updated_at: v
            .get("updatedAt")
            .and_then(|x| x.as_str())
            .and_then(iso_to_epoch),
        kind: JobKind::Background,
        detail: s("detail"),
        needs: s("needs"),
        prs,
        tokens: v.get("tokens").and_then(|x| x.as_u64()).unwrap_or(0),
        origin_cwd: s("originCwd"),
        session_dir,
        model,
        session_id: s("sessionId"),
        transcript: opt("linkScanPath"),
        ..Default::default()
    })
}

/// Sort key: agents that need you first, then working, idle, finished; newest
/// `updated_at` first within a stage.
pub fn rank_job(j: &Job) -> (AgentStage, i64) {
    (j.stage(), -j.updated_at.unwrap_or(0))
}

/// Scan `~/.claude/jobs/*/state.json` into ranked jobs (empty on any IO failure).
pub fn gather_jobs() -> Vec<Job> {
    let Some(home) = claude_home() else {
        return vec![];
    };
    let Ok(entries) = std::fs::read_dir(home.join("jobs")) else {
        return vec![];
    };
    let mut out = Vec::new();
    for e in entries.flatten() {
        if !e.path().is_dir() {
            continue;
        }
        let id = e.file_name().to_string_lossy().into_owned();
        if let Ok(txt) = std::fs::read_to_string(e.path().join("state.json")) {
            if let Some(mut job) = parse_state(&id, &txt) {
                job.worktree_gone = job
                    .worktree_path
                    .as_deref()
                    .is_some_and(|p| !std::path::Path::new(p).exists());
                let transcript = job
                    .transcript
                    .clone()
                    .map(std::path::PathBuf::from)
                    .or_else(|| super::model::session_transcript(&home, &job.cwd, &job.session_id));
                if let Some(m) = transcript
                    .as_deref()
                    .and_then(super::model::transcript_model)
                {
                    job.model = m;
                }
                out.push(job);
            }
        }
    }
    out.sort_by_key(rank_job);
    out
}

/// Parse a `timeline.jsonl` body, skipping unparseable lines.
pub fn parse_timeline(s: &str) -> Vec<JobEvent> {
    s.lines()
        .filter_map(|line| {
            let v: Value = serde_json::from_str(line).ok()?;
            Some(JobEvent {
                at: v.get("at").and_then(|x| x.as_i64()).unwrap_or(0),
                state: v
                    .get("state")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                detail: v
                    .get("detail")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                text: v
                    .get("text")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
            })
        })
        .collect()
}

/// The recent timeline of an agent, whichever tool it runs in.
pub fn timeline_for(job: &Job) -> Vec<JobEvent> {
    const TAIL: usize = 200;
    match (job.tool, job.transcript.as_deref()) {
        (Tool::Codex, Some(rollout)) => crate::collect::codex::read_timeline(rollout, TAIL),
        (Tool::Grok, Some(updates)) => crate::collect::grok::read_timeline(updates, TAIL),
        _ => read_timeline(&job.id, TAIL),
    }
}

/// Read the last `tail` events of a job's timeline (empty on IO failure).
pub fn read_timeline(job_id: &str, tail: usize) -> Vec<JobEvent> {
    let Some(home) = claude_home() else {
        return vec![];
    };
    let p = home.join("jobs").join(job_id).join("timeline.jsonl");
    let Ok(txt) = std::fs::read_to_string(p) else {
        return vec![];
    };
    let all = parse_timeline(&txt);
    if all.len() > tail {
        all[all.len() - tail..].to_vec()
    } else {
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &str = r#"{"state":"working","tempo":"active","inFlight":{"tasks":2,"queued":1},
        "intent":"do the thing","name":"Governour","cwd":"/repo",
        "worktreePath":"/repo/.claude/worktrees/x","worktreeBranch":"worktree-x",
        "detail":"running the\n  test suite","needs":"",
        "children":[{"id":"41","kind":"pr","href":"https://x/pull/41"},{"id":"n1","kind":"note"},{"id":"43","kind":"pr"}],
        "tokens":147667,"originCwd":"/repo","sessionId":"abc-def",
        "respawnFlags":["--agent","claude","--model","opus","--name","Governour"],
        "linkScanPath":"/h/.claude/projects/-repo--claude-worktrees-x/abc.jsonl",
        "createdAt":"2026-06-22T13:36:49.894Z","updatedAt":"2026-06-22T13:39:17.364Z"}"#;

    #[test]
    fn spots_a_final_message_that_asks_you_something() {
        let asks = "I fixed the build.\n\n**Should I also push the branch?**\n";
        assert_eq!(
            question_in(asks).as_deref(),
            Some("Should I also push the branch?")
        );
        let wants = "Both options work.\nLet me know which one you prefer.";
        assert_eq!(
            question_in(wants).as_deref(),
            Some("Let me know which one you prefer.")
        );
        assert_eq!(question_in("Done. All 47 tests pass."), None);
        // A question long before the end isn't the agent asking now.
        let old = "Why was it slow?\nBecause of X.\nFixed X.\nAdded a test.\nPushed.\nCI green.";
        assert_eq!(question_in(old), None);
        assert_eq!(question_in(""), None);
    }

    #[test]
    fn parses_core_fields() {
        let j = parse_state("abc123", SAMPLE).unwrap();
        assert_eq!(j.id, "abc123");
        assert_eq!(j.name, "Governour");
        assert_eq!(j.state, "working");
        assert_eq!(j.tasks, 2);
        assert_eq!(j.queued, 1);
        assert_eq!(j.worktree_branch.as_deref(), Some("worktree-x"));
        assert!(j.updated_at.unwrap() > j.created_at.unwrap());
        // The richer fields the Jobs table and detail view show.
        assert_eq!(j.prs, vec!["41", "43"]); // only `kind: pr` children
        assert_eq!(j.tokens, 147_667);
        assert_eq!(j.origin_cwd, "/repo");
        assert_eq!(j.session_dir, "-repo--claude-worktrees-x");
        // Launch alias, until `gather_jobs` reads the real id from the transcript.
        assert_eq!(j.model, "opus");
        assert_eq!(j.session_id, "abc-def");
        assert!(j.transcript.as_deref().unwrap().ends_with("/abc.jsonl"));
        // No `--model` flag (the account default): unknown, not a guess.
        assert_eq!(
            parse_state("x", r#"{"respawnFlags":["--name","a"]}"#)
                .unwrap()
                .model,
            ""
        );
        assert_eq!(j.stage(), AgentStage::Working);
        assert_eq!(j.doing(), "running the test suite"); // whitespace collapsed
    }

    #[test]
    fn stage_and_doing_reflect_what_the_agent_needs() {
        let mut j = parse_state(
            "a",
            r#"{"state":"blocked","needs":"pick a router","detail":"d"}"#,
        )
        .unwrap();
        assert_eq!(j.stage(), AgentStage::NeedsYou);
        assert_eq!(j.doing(), "needs: pick a router");
        // A live permission prompt overrides a stale "working" state.
        j.state = "working".into();
        j.needs.clear();
        j.live_status = Some("waiting".into());
        j.waiting_for = Some("permission prompt".into());
        assert_eq!(j.stage(), AgentStage::NeedsYou);
        assert_eq!(j.doing(), "needs: permission prompt");
        // Finished / unknown states.
        j.live_status = None;
        j.state = "done".into();
        assert!(j.stage().is_finished());
        j.state = "failed".into();
        assert_eq!(j.stage(), AgentStage::Failed);
        j.kind = JobKind::Orphan;
        assert_eq!(j.stage(), AgentStage::NoAgent);
    }

    #[test]
    fn tolerates_missing_optional() {
        let j = parse_state("z", r#"{"state":"idle"}"#).unwrap();
        assert_eq!(j.tasks, 0);
        assert!(j.worktree_path.is_none());
        assert_eq!(j.name, "z"); // falls back to id when name absent
    }

    fn mk(state: &str, tempo: &str, updated: i64) -> Job {
        Job {
            id: "x".into(),
            name: "x".into(),
            state: state.into(),
            tempo: tempo.into(),
            updated_at: Some(updated),
            ..Default::default()
        }
    }

    #[test]
    fn ranks_needs_you_first_then_working_then_finished() {
        let mut v = [
            mk("done", "idle", 100),
            mk("working", "active", 50),
            mk("blocked", "blocked", 80),
            mk("working", "active", 90),
        ];
        v.sort_by_key(rank_job);
        assert_eq!(v[0].state, "blocked");
        // Within a stage, the most recently active agent leads.
        assert_eq!(
            (v[1].state.as_str(), v[1].updated_at),
            ("working", Some(90))
        );
        assert_eq!(v[2].updated_at, Some(50));
        assert_eq!(v[3].state, "done");
    }

    #[test]
    fn parses_timeline_lines() {
        let s = "{\"at\":1,\"state\":\"working\",\"detail\":\"a\",\"text\":\"x\"}\nbad line\n{\"at\":2,\"state\":\"done\",\"detail\":\"b\",\"text\":\"y\"}";
        let ev = parse_timeline(s);
        assert_eq!(ev.len(), 2); // bad line skipped
        assert_eq!(ev[1].state, "done");
    }
}
