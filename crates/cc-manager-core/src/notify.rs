//! Telling the user that a session wants them: it waits for an answer, it has
//! finished a long turn, it failed, or it is gone.
//!
//! One background process, the watcher (`cc-manager watch`), looks at the sessions
//! every few seconds, compares with what it saw before and sends a desktop
//! notification, and runs the configured command, for every change worth one. It
//! is started by whatever part of the manager runs first and ends by itself a
//! minute after the last session.

use crate::{
    config::{self, Config, NotifyConfig, State},
    recovery,
    sessions::{self, Host, Session},
    status::Phase,
    tmux::Tmux,
};
use anyhow::Result;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// What happened to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    NeedsYou,
    Finished,
    Failed,
    Ended,
}

impl Kind {
    /// The word the command hook gets in `CCM_EVENT`.
    pub fn word(self) -> &'static str {
        match self {
            Kind::NeedsYou => "needs-you",
            Kind::Finished => "finished",
            Kind::Failed => "failed",
            Kind::Ended => "ended",
        }
    }

    fn wanted(self, cfg: &NotifyConfig) -> bool {
        match self {
            Kind::NeedsYou => cfg.needs_you,
            Kind::Finished => cfg.finished,
            Kind::Failed => cfg.failed,
            Kind::Ended => cfg.ended,
        }
    }
}

/// One thing to tell the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub key: String,
    pub kind: Kind,
    /// The name of the session's tab.
    pub session: String,
    pub dir: String,
    /// The detail: what it waits for, how long it worked.
    pub detail: String,
}

impl Note {
    pub fn title(&self) -> String {
        match self.kind {
            Kind::NeedsYou => format!("{} needs you", self.session),
            Kind::Finished => format!("{} has finished", self.session),
            Kind::Failed => format!("{} failed", self.session),
            Kind::Ended => format!("{} ended", self.session),
        }
    }

    pub fn body(&self) -> String {
        let dir = config::tilde(&self.dir);
        match self.detail.is_empty() {
            true => dir,
            false => format!("{} · {dir}", self.detail),
        }
    }
}

/// What the watcher remembers of a session between two looks.
#[derive(Debug, Clone)]
struct Seen {
    phase: Phase,
    session: String,
    dir: String,
    /// When the turn that is running began, in the watcher's seconds.
    turn_start: Option<u64>,
}

/// Turns looks at the sessions into notes.
#[derive(Debug, Default)]
pub struct Tracker {
    seen: HashMap<String, Seen>,
    /// The first look only takes stock: what is already so is no news.
    primed: bool,
}

impl Tracker {
    /// `now` is any clock in seconds; `min_work` is how long a turn must have run
    /// for its end to be worth a note.
    pub fn step(&mut self, now: u64, min_work: u64, sessions: &[Session]) -> Vec<Note> {
        let mut notes = Vec::new();
        let note = |seen: &Seen, key: &str, kind: Kind, detail: String| Note {
            key: key.to_string(),
            kind,
            session: seen.session.clone(),
            dir: seen.dir.clone(),
            detail,
        };
        for session in sessions {
            let phase = session.phase();
            let before = self.seen.get(&session.key);
            let mut turn_start = before.and_then(|b| b.turn_start);
            // A turn runs from the first moment of work until the session is idle
            // again; waiting for an answer in between is part of it.
            match &phase {
                Phase::Working | Phase::Shell => turn_start = turn_start.or(Some(now)),
                Phase::NeedsYou(_) => {}
                _ => turn_start = None,
            }
            let seen = Seen {
                phase: phase.clone(),
                session: session.name.clone(),
                dir: session.cwd.clone(),
                turn_start,
            };
            let changed = before.is_none_or(|b| b.phase != phase);
            if self.primed && changed {
                match &phase {
                    Phase::NeedsYou(what) => {
                        notes.push(note(&seen, &session.key, Kind::NeedsYou, what.clone()));
                    }
                    Phase::Failed(code) => {
                        let detail = code.map(|c| format!("exit {c}")).unwrap_or_default();
                        notes.push(note(&seen, &session.key, Kind::Failed, detail));
                    }
                    Phase::Idle => {
                        let worked = before
                            .and_then(|b| b.turn_start)
                            .map(|start| now.saturating_sub(start));
                        if let Some(worked) = worked.filter(|w| *w >= min_work) {
                            let detail = format!("after {}", spell(worked));
                            notes.push(note(&seen, &session.key, Kind::Finished, detail));
                        }
                    }
                    _ => {}
                }
            }
            self.seen.insert(session.key.clone(), seen);
        }
        // A session that is gone in the middle of its work.
        let gone: Vec<String> = self
            .seen
            .keys()
            .filter(|key| !sessions.iter().any(|s| s.key == **key))
            .cloned()
            .collect();
        for key in gone {
            if let Some(seen) = self.seen.remove(&key)
                && self.primed
                && matches!(
                    seen.phase,
                    Phase::Working | Phase::Shell | Phase::NeedsYou(_)
                )
            {
                let detail = match &seen.phase {
                    Phase::NeedsYou(_) => "while it waited for you",
                    _ => "while it worked",
                };
                notes.push(note(&seen, &key, Kind::Ended, detail.to_string()));
            }
        }
        self.primed = true;
        notes
    }
}

/// `45s`, `3m`, `1h 20m`.
fn spell(seconds: u64) -> String {
    match seconds {
        0..=59 => format!("{seconds}s"),
        60..=3599 => format!("{}m", seconds / 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// The sessions on screen in a terminal that has the focus: the user sees those.
pub fn viewed(cfg: &Config, sessions: &[Session]) -> HashSet<String> {
    let mut servers: Vec<Tmux> = Vec::new();
    for session in sessions {
        if let Some((tmux, _, _)) = session.tmux(cfg)
            && !servers.contains(&tmux)
        {
            servers.push(tmux);
        }
    }
    let mut out = HashSet::new();
    for server in servers {
        let Ok(clients) = server.run(["list-clients", "-F", "#{client_session}\t#{client_flags}"])
        else {
            continue;
        };
        for line in clients.lines() {
            let Some((name, flags)) = line.split_once('\t') else {
                continue;
            };
            if !flags.split(',').any(|f| f == "focused") {
                continue;
            }
            out.extend(
                sessions
                    .iter()
                    .filter(|s| {
                        s.tmux(cfg)
                            .is_some_and(|(tmux, session, _)| tmux == server && session == name)
                    })
                    .map(|s| s.key.clone()),
            );
        }
    }
    out
}

/// Show the note on the desktop and hand it to the configured command.
pub fn send(cfg: &NotifyConfig, note: &Note) {
    let (title, body) = (note.title(), note.body());
    if cfg.desktop {
        let icon = match note.kind {
            Kind::NeedsYou => "dialog-question",
            Kind::Finished => "dialog-information",
            Kind::Failed | Kind::Ended => "dialog-error",
        };
        let urgency = match note.kind {
            Kind::NeedsYou | Kind::Failed => "normal",
            Kind::Finished | Kind::Ended => "low",
        };
        // A newer note about a session replaces the older one.
        let tag = format!("cc-manager-{}", note.key);
        let mut command = Command::new("notify-send");
        command
            .args(["-a", "CC Manager", "-i", icon, "-u", urgency])
            .args([
                "-h",
                &format!("string:x-canonical-private-synchronous:{tag}"),
            ])
            .args(["-h", &format!("string:x-dunst-stack-tag:{tag}")])
            .args(["--", &title, &body]);
        run_detached(command);
    }
    if !cfg.command.trim().is_empty() {
        let mut command = Command::new("sh");
        command
            .args(["-c", &cfg.command])
            .env("CCM_EVENT", note.kind.word())
            .env("CCM_SESSION", &note.session)
            .env("CCM_DIR", &note.dir)
            .env("CCM_DETAIL", &note.detail)
            .env("CCM_TEXT", format!("{title}: {body}"));
        run_detached(command);
    }
}

/// Start a command and do not wait for it; a thread takes its exit status.
fn run_detached(mut command: Command) {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn lock_file() -> std::path::PathBuf {
    config::state_dir().join("watch.lock")
}

/// Take the lock only one watcher can hold. None when one is running.
fn take_lock() -> Option<std::fs::File> {
    use std::os::fd::AsRawFd;
    std::fs::create_dir_all(config::state_dir()).ok()?;
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_file())
        .ok()?;
    // SAFETY: flock on a descriptor that is open for the length of the call.
    let taken = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0;
    taken.then_some(file)
}

/// Start the watcher unless one runs. Called by every part of the manager that
/// starts or shows sessions.
pub fn ensure_watcher(cfg: &Config, exe: &Path) {
    use std::os::unix::process::CommandExt;
    if !cfg.watcher {
        return;
    }
    // The lock is free: no watcher. It is released here and taken by the new one;
    // should two start at once, the second finds it taken and leaves.
    let Some(lock) = take_lock() else { return };
    drop(lock);
    let mut command = Command::new(exe);
    if let Some(file) = &cfg.file {
        command.arg("--config").arg(file);
    }
    command
        .arg("watch")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Its own session: it outlives the terminal and the dashboard.
        .process_group(0);
    // SAFETY: setsid is async-signal-safe and touches nothing of this process.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    if let Ok(mut child) = command.spawn() {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// The watcher: look, note, tell, until no session is left for a minute.
/// `load` reads the configuration again, so a change applies without a restart.
pub fn watch(load: impl Fn() -> Result<Config>, verbose: bool) -> Result<()> {
    let Some(_lock) = take_lock() else {
        if verbose {
            println!("a watcher is running already: stop it first to watch here");
        }
        return Ok(());
    };
    let exe = std::env::current_exe()?;
    let built = std::fs::metadata(&exe).and_then(|m| m.modified()).ok();
    let mut tracker = Tracker::default();
    let mut pruner = sessions::Pruner::default();
    let started = Instant::now();
    let mut empty_since: Option<Instant> = None;
    loop {
        let cfg = load()?;
        let state = State::load();
        let mut list = sessions::discover(&cfg);
        sessions::read_screens(&cfg, &mut list);
        sessions::arrange(&mut list, &cfg, &state);
        recovery::observe(&cfg, &state, &list);
        pruner.run(&list);
        let notes = tracker.step(started.elapsed().as_secs(), cfg.notify.min_work_secs, &list);
        if !notes.is_empty() {
            let viewed = match cfg.notify.quiet_when_viewing {
                true => viewed(&cfg, &list),
                false => HashSet::new(),
            };
            for note in notes {
                let seen_anyway = viewed.contains(&note.key)
                    && matches!(note.kind, Kind::NeedsYou | Kind::Finished);
                let why_not = if !cfg.notify.enabled {
                    Some("notifications are off")
                } else if !note.kind.wanted(&cfg.notify) {
                    Some("this kind is turned off")
                } else if state.muted.contains(&note.key) {
                    Some("the session is muted")
                } else if seen_anyway {
                    Some("the session is on screen")
                } else {
                    None
                };
                if verbose {
                    let outcome = why_not.map_or("sent".into(), |why| format!("not sent: {why}"));
                    println!("{}: {} · {outcome}", note.title(), note.body());
                }
                if why_not.is_none() {
                    send(&cfg.notify, &note);
                }
            }
        }
        // Sessions in other terminals count: they are watched too.
        let any = list
            .iter()
            .any(|s| s.live.is_some() || matches!(s.host, Host::Managed { .. }));
        match (any, empty_since) {
            (true, _) => empty_since = None,
            (false, None) => empty_since = Some(Instant::now()),
            (false, Some(since)) if since.elapsed() > Duration::from_secs(60) => return Ok(()),
            _ => {}
        }
        // A newer program was installed: leave, the next start brings it.
        let now_built = std::fs::metadata(&exe).and_then(|m| m.modified()).ok();
        if now_built != built || !cfg.watcher {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(cfg.refresh_ms.clamp(500, 10_000)));
    }
}

/// Seconds since 1970, for texts that need a real time.
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::{LiveSession, Stats};

    fn session(key: &str, status: &str, waiting_for: Option<&str>) -> Session {
        let live: LiveSession = serde_json::from_value(serde_json::json!({
            "pid": 1,
            "sessionId": "id",
            "cwd": "/work/x",
            "status": status,
            "waitingFor": waiting_for,
        }))
        .unwrap();
        Session {
            key: key.into(),
            host: Host::External,
            live: Some(live),
            cwd: "/work/x".into(),
            name: key.to_uppercase(),
            own_name: key.into(),
            started: 0,
            stats: Stats::default(),
            dead: false,
            exit: None,
            asks: None,
            shells: 0,
            screen_mode: None,
        }
    }

    fn kinds(notes: &[Note]) -> Vec<(String, Kind)> {
        notes.iter().map(|n| (n.key.clone(), n.kind)).collect()
    }

    #[test]
    fn a_question_before_the_first_report_counts() {
        // Claude Code lists the session but says nothing of it: its picker is open.
        let mut quiet = session("a", "", None);
        assert_eq!(quiet.phase(), Phase::Other("running".into()));
        quiet.asks = Some("pick a conversation".into());
        assert_eq!(quiet.phase(), Phase::NeedsYou("pick a conversation".into()));
        // What Claude Code reports wins over what the screen seems to say.
        let mut busy = session("b", "busy", None);
        busy.asks = Some("pick a conversation".into());
        assert_eq!(busy.phase(), Phase::Working);
    }

    #[test]
    fn what_is_already_so_is_no_news() {
        let mut tracker = Tracker::default();
        let list = [
            session("a", "waiting", Some("permission prompt")),
            session("b", "busy", None),
        ];
        assert!(tracker.step(0, 20, &list).is_empty());
        assert!(tracker.step(5, 20, &list).is_empty());
    }

    #[test]
    fn a_long_turn_is_told_a_short_one_is_not() {
        let mut tracker = Tracker::default();
        let busy = |k: &str| session(k, "busy", None);
        let idle = |k: &str| session(k, "idle", None);
        assert!(tracker.step(0, 20, &[idle("a"), idle("b")]).is_empty());
        assert!(tracker.step(10, 20, &[busy("a"), busy("b")]).is_empty());
        // b stops after 5 seconds, a after 50.
        assert!(tracker.step(15, 20, &[busy("a"), idle("b")]).is_empty());
        let notes = tracker.step(60, 20, &[idle("a"), idle("b")]);
        assert_eq!(kinds(&notes), [("a".to_string(), Kind::Finished)]);
        assert_eq!(notes[0].detail, "after 50s");
        assert_eq!(notes[0].title(), "A has finished");
        // Idle stays idle: told once.
        assert!(tracker.step(70, 20, &[idle("a"), idle("b")]).is_empty());
    }

    #[test]
    fn a_question_is_told_and_belongs_to_the_turn() {
        let mut tracker = Tracker::default();
        tracker.step(0, 20, &[session("a", "idle", None)]);
        tracker.step(1, 20, &[session("a", "busy", None)]);
        let notes = tracker.step(4, 20, &[session("a", "waiting", Some("permission prompt"))]);
        assert_eq!(kinds(&notes), [("a".to_string(), Kind::NeedsYou)]);
        assert_eq!(notes[0].body(), "permission prompt · /work/x");
        // Still waiting: told once. Another question: told again.
        assert!(
            tracker
                .step(9, 20, &[session("a", "waiting", Some("permission prompt"))])
                .is_empty()
        );
        let notes = tracker.step(12, 20, &[session("a", "waiting", Some("input needed"))]);
        assert_eq!(notes.len(), 1);
        // Answered, works on, done: the turn began at second 1.
        tracker.step(30, 20, &[session("a", "busy", None)]);
        let notes = tracker.step(41, 20, &[session("a", "idle", None)]);
        assert_eq!(notes[0].detail, "after 40s");
    }

    #[test]
    fn a_session_lost_at_work_is_told() {
        let mut tracker = Tracker::default();
        tracker.step(
            0,
            20,
            &[session("a", "busy", None), session("b", "idle", None)],
        );
        let notes = tracker.step(3, 20, &[]);
        assert_eq!(kinds(&notes), [("a".to_string(), Kind::Ended)]);
        // A session that shows up waiting is news at once.
        let notes = tracker.step(6, 20, &[session("c", "waiting", None)]);
        assert_eq!(kinds(&notes), [("c".to_string(), Kind::NeedsYou)]);
    }

    #[test]
    fn times_are_spelled() {
        assert_eq!(spell(45), "45s");
        assert_eq!(spell(185), "3m");
        assert_eq!(spell(4800), "1h 20m");
    }
}
