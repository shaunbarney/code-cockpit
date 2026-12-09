//! Which model an agent is running, read from its session transcript.
//!
//! Neither `~/.claude/jobs/*/state.json` nor `claude agents --json` reports the
//! model. The transcript does: every assistant message carries `message.model`,
//! so the newest one is the model the agent is on *now* (it follows a mid-session
//! `/model` switch, which the launch flag wouldn't).
//!
//! Transcripts grow to tens of MB, so only the tail is read, and each file is
//! re-read at most every [`RECHECK`].

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

/// How often a transcript is looked at again. A model change is rare, so this
/// trades a few seconds of lag for not re-reading busy transcripts every tick.
const RECHECK: Duration = Duration::from_secs(10);
/// Tail sizes to try, smallest first. One huge tool result can push the last
/// assistant message out of the small window.
const TAILS: [u64; 2] = [256 * 1024, 4 * 1024 * 1024];

struct Entry {
    checked: Instant,
    len: u64,
    model: Option<String>,
}

fn cache() -> &'static Mutex<HashMap<PathBuf, Entry>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Entry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The model of the newest main-thread assistant message in a chunk of
/// transcript JSONL. Skips subagent (`isSidechain`) messages and the
/// `<synthetic>` placeholder the CLI writes for locally generated replies.
pub fn parse_tail_model(text: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        // Cheap pre-filter: most lines are tool results with no model at all.
        if !line.contains("\"model\"") {
            return None;
        }
        let v: Value = serde_json::from_str(line).ok()?;
        if v.get("type").and_then(|t| t.as_str()) != Some("assistant")
            || v.get("isSidechain").and_then(|s| s.as_bool()) == Some(true)
        {
            return None;
        }
        let m = v.get("message")?.get("model")?.as_str()?;
        (!m.is_empty() && !m.starts_with('<')).then(|| m.to_string())
    })
}

fn read_tail(path: &Path, len: u64, bytes: u64) -> Option<String> {
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(len.saturating_sub(bytes))).ok()?;
    let mut buf = Vec::new();
    f.take(bytes).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// The model a transcript's session is currently on (`None` if unreadable or
/// it has no assistant message yet). Cached; cheap to call every refresh tick.
pub fn transcript_model(path: &Path) -> Option<String> {
    let len = std::fs::metadata(path).ok()?.len();
    if let Ok(c) = cache().lock() {
        if let Some(e) = c.get(path) {
            if e.len == len || e.checked.elapsed() < RECHECK {
                return e.model.clone();
            }
        }
    }
    let mut model = None;
    for bytes in TAILS {
        model = read_tail(path, len, bytes)
            .as_deref()
            .and_then(parse_tail_model);
        if model.is_some() || bytes >= len {
            break;
        }
    }
    if let Ok(mut c) = cache().lock() {
        // Nothing in the tail this time: keep what we knew rather than blanking.
        if model.is_none() {
            model = c.get(path).and_then(|e| e.model.clone());
        }
        c.insert(
            path.to_path_buf(),
            Entry {
                checked: Instant::now(),
                len,
                model: model.clone(),
            },
        );
    }
    model
}

/// Transcript path for a session that has no job directory (an interactive
/// session): `~/.claude/projects/<encoded cwd>/<session id>.jsonl`. Falls back
/// to searching every project directory, since a session keeps the directory it
/// was *started* in even after it moves.
pub fn session_transcript(home: &Path, cwd: &str, session_id: &str) -> Option<PathBuf> {
    if session_id.is_empty() {
        return None;
    }
    let projects = home.join("projects");
    let file = format!("{session_id}.jsonl");
    let direct = projects
        .join(super::link::encode_project_dir(cwd))
        .join(&file);
    if direct.is_file() {
        return Some(direct);
    }
    std::fs::read_dir(&projects)
        .ok()?
        .flatten()
        .map(|e| e.path().join(&file))
        .find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asst(model: &str, sidechain: bool) -> String {
        format!(
            r#"{{"type":"assistant","isSidechain":{sidechain},"message":{{"id":"m","model":"{model}","content":[]}}}}"#
        )
    }

    #[test]
    fn newest_main_thread_assistant_message_wins() {
        let text = [
            asst("claude-opus-5-5", false),
            r#"{"type":"user","message":{"content":"the \"model\" word in a prompt"}}"#.to_string(),
            asst("claude-fable-5-2", false),
            // A subagent on a cheaper model, then a local placeholder reply.
            asst("claude-haiku-5-5", true),
            asst("<synthetic>", false),
        ]
        .join("\n");
        assert_eq!(parse_tail_model(&text).as_deref(), Some("claude-fable-5-2"));
    }

    #[test]
    fn a_cut_off_first_line_and_junk_are_ignored() {
        let text = format!(
            "\"model\":\"claude-x\",\"truncated\n{}\nnot json \"model\"\n",
            asst("claude-opus-5-5", false)
        );
        assert_eq!(parse_tail_model(&text).as_deref(), Some("claude-opus-5-5"));
        assert_eq!(parse_tail_model("{}\n"), None);
    }

    #[test]
    fn reads_the_tail_of_a_transcript_file() {
        let dir = std::env::temp_dir().join(format!("cockpit-model-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("projects/-r")).unwrap();
        let path = dir.join("projects/-r/abc.jsonl");
        // Pad past the small tail window so the seek path is exercised.
        let filler = format!("{{\"type\":\"user\",\"pad\":\"{}\"}}\n", "x".repeat(1000));
        let mut body = asst("claude-old-1", false) + "\n";
        body.push_str(&filler.repeat(400));
        body.push_str(&asst("claude-opus-5-5", false));
        body.push('\n');
        std::fs::write(&path, body).unwrap();

        assert_eq!(transcript_model(&path).as_deref(), Some("claude-opus-5-5"));
        assert_eq!(session_transcript(&dir, "/r", "abc"), Some(path.clone()));
        // Session started elsewhere: found by scanning the project dirs.
        assert_eq!(session_transcript(&dir, "/moved", "abc"), Some(path));
        assert_eq!(session_transcript(&dir, "/r", "nope"), None);
        assert_eq!(transcript_model(&dir.join("missing.jsonl")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
