//! What Claude Code itself writes to disk: the registry of running sessions
//! (`~/.claude/sessions/<pid>.json`) and the transcripts (`~/.claude/projects/<slug>/<id>.jsonl`).

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub fn claude_dir() -> PathBuf {
    match std::env::var_os("CLAUDE_CONFIG_DIR") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => dirs::home_dir().unwrap_or_default().join(".claude"),
    }
}

/// One entry of Claude Code's own registry of running sessions.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveSession {
    pub pid: u32,
    pub session_id: String,
    pub cwd: String,
    #[serde(default)]
    pub started_at: u64,
    pub name: Option<String>,
    /// Who named the session: `user`, or `auto` for a name Claude Code made up.
    pub name_source: Option<String>,
    pub status: Option<String>,
    /// What the session waits for while its status is `waiting`.
    pub waiting_for: Option<String>,
    pub status_updated_at: Option<u64>,
    /// When the user last sent a prompt, Unix milliseconds.
    pub prompted_at: Option<u64>,
    pub updated_at: Option<u64>,
    pub version: Option<String>,
    pub kind: Option<String>,
    pub tmux: Option<String>,
    pub proc_start: Option<String>,
}

/// Options worth giving a session again when it is started anew, and whether each takes a value. A
/// prompt given on the command line must not be sent a second time, so everything else is dropped.
const KEPT_OPTIONS: &[(&str, bool)] = &[
    ("--model", true),
    ("--effort", true),
    ("--name", true),
    ("-n", true),
    ("--permission-mode", true),
    ("--settings", true),
    ("--agent", true),
    ("--dangerously-skip-permissions", false),
    ("--allow-dangerously-skip-permissions", false),
];

/// The options of a Claude Code command line that are kept when the session is started again.
pub fn kept_args(words: &[String]) -> Vec<String> {
    let mut kept = Vec::new();
    let mut rest = words.iter().skip(1);
    while let Some(word) = rest.next() {
        let name = word.split('=').next().unwrap_or(word);
        let Some((_, takes_value)) = KEPT_OPTIONS.iter().find(|(option, _)| *option == name) else {
            continue;
        };
        kept.push(word.clone());
        if *takes_value
            && !word.contains('=')
            && let Some(value) = rest.next()
        {
            kept.push(value.clone());
        }
    }
    kept
}

/// The options a running Claude Code was started with that are kept when it is started again.
pub fn launch_args(pid: u32) -> Vec<String> {
    let Ok(raw) = fs::read(format!("/proc/{pid}/cmdline")) else {
        return Vec::new();
    };
    let words: Vec<String> = raw
        .split(|byte| *byte == 0)
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
    kept_args(&words)
}

/// Start time of a process (field 22 of `/proc/<pid>/stat`), `None` when it is gone.
fn proc_start(pid: u32) -> Option<String> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19).map(str::to_string)
}

/// Interactive Claude Code sessions that are running right now.
pub fn live_sessions() -> Vec<LiveSession> {
    let mut out = Vec::new();
    let Ok(dir) = fs::read_dir(claude_dir().join("sessions")) else {
        return out;
    };
    for entry in dir.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(session) = serde_json::from_str::<LiveSession>(&text) else {
            continue;
        };
        // The file outlives a crashed process, and the pid may have been reused since.
        let Some(start) = proc_start(session.pid) else {
            continue;
        };
        if session.proc_start.as_ref().is_some_and(|s| *s != start) {
            continue;
        }
        if session.kind.as_deref().is_some_and(|k| k != "interactive") {
            continue;
        }
        out.push(session);
    }
    out
}

/// The tmux socket and pane a process runs in, from its environment.
pub fn proc_tmux(pid: u32) -> Option<(PathBuf, String)> {
    let env = fs::read(format!("/proc/{pid}/environ")).ok()?;
    let (mut socket, mut pane) = (None, None);
    for var in env.split(|b| *b == 0) {
        let var = String::from_utf8_lossy(var);
        if let Some(v) = var.strip_prefix("TMUX=") {
            socket = v.split(',').next().map(PathBuf::from);
        } else if let Some(v) = var.strip_prefix("TMUX_PANE=") {
            pane = Some(v.to_string());
        }
    }
    Some((socket?, pane?))
}

/// Directory name Claude Code uses for a working directory under `projects/`.
pub fn slug(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Find the transcript of a session.
pub fn transcript_path(session_id: &str, cwd: &str) -> Option<PathBuf> {
    let projects = claude_dir().join("projects");
    let file = format!("{session_id}.jsonl");
    let direct = projects.join(slug(cwd)).join(&file);
    if direct.is_file() {
        return Some(direct);
    }
    // The session may have been started in another directory.
    fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|e| e.path().join(&file))
        .find(|p| p.is_file())
}

/// The permission mode a transcript recorded last, read from its end only: cheap
/// enough for the bar, which starts a new process every time it is drawn.
pub fn tail_mode(transcript: &Path) -> Option<String> {
    const TAIL: u64 = 512 * 1024;
    let mut file = File::open(transcript).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let key = "\"permissionMode\":\"";
    let at = text.rfind(key)? + key.len();
    let mode = text[at..].split('"').next()?;
    (!mode.is_empty() && mode.len() < 40).then(|| mode.to_string())
}

/// The name of a conversation: the one the user gave it, else the title Claude Code
/// made for it. Both are written into the transcript again and again, so its end
/// has them.
pub fn title_of(transcript: &Path) -> Option<String> {
    const TAIL: u64 = 1024 * 1024;
    let mut file = File::open(transcript).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL))).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let last = |kind: &str, field: &str| {
        let mark = format!("\"type\":\"{kind}\"");
        text.lines().rev().find_map(|line| {
            let entry: serde_json::Value =
                serde_json::from_str(line.contains(&mark).then_some(line)?).ok()?;
            let title = entry.get(field)?.as_str()?.trim();
            (entry["type"] == kind && !title.is_empty()).then(|| title.to_string())
        })
    };
    last("custom-title", "customTitle").or_else(|| last("ai-title", "aiTitle"))
}

/// Numbers read from a transcript.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Stats {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Tokens in the context window at the last response.
    pub context: u64,
    /// Number of model responses.
    pub responses: u64,
    /// Tokens spent by subagents (already included in the sums above).
    pub subagents: u64,
    /// Unix seconds of the last response.
    pub last_response: Option<i64>,
    /// The permission mode as the transcript last recorded it (`plan`, `auto`, ...).
    pub mode: Option<String>,
    /// The last prompt the user sent, shortened.
    pub last_prompt: Option<String>,
}

impl Stats {
    /// Tokens that count: input, cache writes and output. Cache reads are nearly free.
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_write
    }
}

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "type", default)]
    kind: String,
    message: Option<Message>,
    effort: Option<String>,
    #[serde(rename = "isSidechain", default)]
    sidechain: bool,
    timestamp: Option<String>,
    #[serde(rename = "permissionMode")]
    permission_mode: Option<String>,
    #[serde(rename = "lastPrompt")]
    last_prompt: Option<String>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<RawUsage>,
}

#[derive(Deserialize)]
struct RawUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
}

/// Reads one transcript file incrementally: every call parses only what was appended.
#[derive(Debug)]
struct FileTracker {
    path: PathBuf,
    offset: u64,
    /// input, output, cache write, cache read per response id. A response is written
    /// once per content block, each time with the usage known so far.
    by_id: HashMap<String, [u64; 4]>,
    sums: [u64; 4],
    model: Option<String>,
    effort: Option<String>,
    context: u64,
    last_timestamp: Option<String>,
    mode: Option<String>,
    last_prompt: Option<String>,
}

impl FileTracker {
    fn new(path: PathBuf) -> Self {
        FileTracker {
            path,
            offset: 0,
            by_id: HashMap::new(),
            sums: [0; 4],
            model: None,
            effort: None,
            context: 0,
            last_timestamp: None,
            mode: None,
            last_prompt: None,
        }
    }

    fn update(&mut self) {
        let Ok(mut file) = File::open(&self.path) else {
            return;
        };
        let len = file.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset {
            *self = FileTracker::new(self.path.clone());
        }
        if len == self.offset || file.seek(SeekFrom::Start(self.offset)).is_err() {
            return;
        }
        let mut reader = BufReader::with_capacity(1 << 16, file);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                // A line without its newline is still being written.
                Ok(n) if n > 0 && line.last() == Some(&b'\n') => {
                    self.offset += n as u64;
                    self.ingest(&line);
                }
                _ => break,
            }
        }
    }

    fn ingest(&mut self, line: &[u8]) {
        // Cheap filter before parsing: transcripts hold many large non-message records.
        let Ok(text) = std::str::from_utf8(line) else {
            return;
        };
        // The two small records that say how the session is set up.
        if text.contains("\"type\":\"permission-mode\"")
            || text.contains("\"type\":\"last-prompt\"")
        {
            if let Ok(record) = serde_json::from_str::<Record>(text) {
                match record.kind.as_str() {
                    "permission-mode" => self.mode = record.permission_mode.or(self.mode.take()),
                    "last-prompt" => {
                        if let Some(prompt) = record.last_prompt {
                            let line = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
                            self.last_prompt = Some(line.chars().take(300).collect());
                        }
                    }
                    _ => {}
                }
            }
            return;
        }
        if !text.contains("\"type\":\"assistant\"") {
            return;
        }
        let Ok(record) = serde_json::from_str::<Record>(text) else {
            return;
        };
        if record.kind != "assistant" {
            return;
        }
        let Some(message) = record.message else {
            return;
        };
        let Some(usage) = message.usage else { return };
        let new = [
            usage.input_tokens.unwrap_or(0),
            usage.output_tokens.unwrap_or(0),
            usage.cache_creation_input_tokens.unwrap_or(0),
            usage.cache_read_input_tokens.unwrap_or(0),
        ];
        let id = message
            .id
            .unwrap_or_else(|| format!("#{}", self.by_id.len()));
        let old = self.by_id.insert(id, new).unwrap_or([0; 4]);
        for i in 0..4 {
            self.sums[i] = self.sums[i] + new[i] - old[i].min(self.sums[i]);
        }
        if let Some(model) = message.model.filter(|m| !m.starts_with('<')) {
            self.model = Some(model);
        }
        if record.effort.is_some() {
            self.effort = record.effort;
        }
        if !record.sidechain {
            self.context = new.iter().sum();
        }
        if record.timestamp.is_some() {
            self.last_timestamp = record.timestamp;
        }
    }
}

/// Statistics of one session: its transcript plus the transcripts of its subagents.
#[derive(Debug)]
pub struct SessionTracker {
    main: FileTracker,
    subagents: HashMap<PathBuf, FileTracker>,
}

impl SessionTracker {
    pub fn new(transcript: PathBuf) -> Self {
        SessionTracker {
            main: FileTracker::new(transcript),
            subagents: HashMap::new(),
        }
    }

    pub fn path(&self) -> &Path {
        &self.main.path
    }

    pub fn update(&mut self) -> Stats {
        self.main.update();
        if let Ok(dir) = fs::read_dir(self.main.path.with_extension("").join("subagents")) {
            for path in dir.flatten().map(|e| e.path()) {
                if path.extension().is_some_and(|e| e == "jsonl") {
                    self.subagents
                        .entry(path.clone())
                        .or_insert_with(|| FileTracker::new(path));
                }
            }
        }
        let mut sums = self.main.sums;
        let mut sub_total = 0;
        for tracker in self.subagents.values_mut() {
            tracker.update();
            for i in 0..4 {
                sums[i] += tracker.sums[i];
            }
            sub_total += tracker.sums[0] + tracker.sums[1] + tracker.sums[2];
        }
        Stats {
            model: self.main.model.clone(),
            effort: self.main.effort.clone(),
            input: sums[0],
            output: sums[1],
            cache_write: sums[2],
            cache_read: sums[3],
            context: self.main.context,
            responses: self.main.by_id.len() as u64,
            subagents: sub_total,
            last_response: self
                .main
                .last_timestamp
                .as_deref()
                .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
                .map(|t| t.timestamp()),
            mode: self.main.mode.clone(),
            last_prompt: self.main.last_prompt.clone(),
        }
    }
}

/// `claude-opus-5-5` → `Opus 5.5`, `claude-sonnet-4-5-20250929` → `Sonnet 4.5`.
pub fn model_name(id: &str) -> String {
    let (id, suffix) = match id.find('[') {
        Some(i) => (&id[..i], &id[i..]),
        None => (id, ""),
    };
    let mut words: Vec<String> = Vec::new();
    let mut version: Vec<&str> = Vec::new();
    for part in id.split('-').filter(|p| *p != "claude") {
        if part.chars().all(|c| c.is_ascii_digit()) {
            if part.len() < 6 {
                version.push(part);
            }
        } else {
            let mut chars = part.chars();
            let first = chars.next().map(|c| c.to_ascii_uppercase()).unwrap_or(' ');
            words.push(format!("{first}{}", chars.as_str()));
        }
    }
    let mut out = words.join(" ");
    if !version.is_empty() {
        out = format!("{out} {}", version.join("."));
    }
    format!("{}{suffix}", out.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_options_are_kept_for_a_restart() {
        let words = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(
            kept_args(&words(
                "/opt/claude-code/bin/claude --resume 1234 --model haiku --effort=low fix-the-bug"
            )),
            ["--model", "haiku", "--effort=low"]
        );
        assert_eq!(
            kept_args(&words(
                "node cli.js -c --dangerously-skip-permissions --name Work --add-dir /x"
            )),
            ["--dangerously-skip-permissions", "--name", "Work"]
        );
        assert!(kept_args(&words("claude --continue")).is_empty());
    }
    use std::io::Write;

    fn assistant(id: &str, model: &str, effort: &str, usage: [u64; 4], sidechain: bool) -> String {
        format!(
            "{{\"type\":\"assistant\",\"isSidechain\":{sidechain},\"effort\":\"{effort}\",\"timestamp\":\"2026-12-19T10:00:00.000Z\",\"message\":{{\"id\":\"{id}\",\"model\":\"{model}\",\"usage\":{{\"input_tokens\":{},\"output_tokens\":{},\"cache_creation_input_tokens\":{},\"cache_read_input_tokens\":{}}}}}}}\n",
            usage[0], usage[1], usage[2], usage[3]
        )
    }

    #[test]
    fn slug_replaces_everything_but_letters_and_digits() {
        assert_eq!(slug("/home/me/.claude/a b_c"), "-home-me--claude-a-b-c");
    }

    #[test]
    fn model_names_are_readable() {
        assert_eq!(model_name("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_name("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(model_name("claude-fable-5-2[1m]"), "Fable 5.2[1m]");
    }

    #[test]
    fn transcript_is_read_incrementally_and_responses_are_counted_once() {
        let path =
            std::env::temp_dir().join(format!("ccm-transcript-{}.jsonl", std::process::id()));
        let mut file = File::create(&path).unwrap();
        // The same response written twice, the second time with its final usage.
        file.write_all(
            assistant("a", "claude-opus-5-5", "high", [10, 1, 100, 1000], false).as_bytes(),
        )
        .unwrap();
        file.write_all(
            assistant("a", "claude-opus-5-5", "high", [10, 50, 100, 1000], false).as_bytes(),
        )
        .unwrap();
        // A record that only quotes an assistant message must not count.
        file.write_all(b"{\"type\":\"user\",\"text\":\"{\\\"type\\\":\\\"assistant\\\"}\"}\n")
            .unwrap();
        file.write_all(
            b"{\"type\":\"assistant\",\"message\":{\"id\":\"e\",\"model\":\"<synthetic>\"}}\n",
        )
        .unwrap();
        let mut tracker = SessionTracker::new(path.clone());
        let stats = tracker.update();
        assert_eq!(
            (
                stats.input,
                stats.output,
                stats.cache_write,
                stats.cache_read
            ),
            (10, 50, 100, 1000)
        );
        assert_eq!(stats.total(), 160);
        assert_eq!(stats.context, 1160);
        assert_eq!(stats.responses, 1);
        assert_eq!(stats.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(stats.effort.as_deref(), Some("high"));
        assert!(stats.last_response.is_some());

        // Appended later: a full record and one that is still being written.
        file.write_all(
            assistant("b", "claude-fable-5-2", "low", [5, 5, 0, 2000], false).as_bytes(),
        )
        .unwrap();
        let partial = assistant("c", "claude-fable-5-2", "low", [900, 900, 900, 900], false);
        file.write_all(partial.trim_end().as_bytes()).unwrap();
        let stats = tracker.update();
        assert_eq!((stats.input, stats.output), (15, 55));
        assert_eq!(stats.context, 2010);
        assert_eq!(stats.responses, 2);
        assert_eq!(stats.model.as_deref(), Some("claude-fable-5-2"));
        file.write_all(b"\n").unwrap();
        assert_eq!(tracker.update().responses, 3);

        // Subagent transcripts add to the sums but not to the context.
        let subagents = path.with_extension("").join("subagents");
        fs::create_dir_all(&subagents).unwrap();
        fs::write(
            subagents.join("agent-1.jsonl"),
            assistant("s", "claude-haiku-5-5", "low", [1, 2, 3, 4], true),
        )
        .unwrap();
        let stats = tracker.update();
        assert_eq!(stats.subagents, 6);
        assert_eq!(stats.input, 916);
        assert_eq!(stats.context, 3600);

        fs::remove_file(&path).unwrap();
        fs::remove_dir_all(path.with_extension("")).unwrap();
    }
}
