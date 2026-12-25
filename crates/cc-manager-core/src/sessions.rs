//! The unified list of sessions: what Claude Code reports as running, matched with
//! the tmux panes that host them.

use crate::{
    claude::{self, LiveSession, SessionTracker, Stats},
    config::{Config, State},
    status::{self, Mode, Phase},
    tmux::Tmux,
};
use anyhow::{Result, bail};
use std::{collections::HashMap, path::PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Host {
    /// In the manager's own tmux server, whose process is `server`.
    Managed {
        session: String,
        pane: String,
        server: u32,
    },
    /// In another tmux server; can be entered, but was not started here.
    Tmux {
        socket: PathBuf,
        session: String,
        pane: String,
    },
    /// In a plain terminal; visible, but cannot be entered.
    External,
    /// Nowhere: it does not run any more, and is remembered until the user starts it
    /// again or forgets it. `until` is when it last ran, Unix seconds.
    Saved { id: String, until: Option<u64> },
}

#[derive(Debug, Clone)]
pub struct Session {
    /// Stable for the life of the session, also across `/clear`.
    pub key: String,
    pub host: Host,
    pub live: Option<LiveSession>,
    pub cwd: String,
    /// The name shown: the one given in the manager, else Claude Code's, else the
    /// directory.
    pub name: String,
    /// The name without the one given in the manager.
    pub own_name: String,
    /// When it started, Unix milliseconds.
    pub started: u64,
    pub stats: Stats,
    /// The program has exited with an error; the pane still shows its last output.
    pub dead: bool,
    /// The exit status of that program.
    pub exit: Option<i32>,
    /// What the screen asks for, where Claude Code's report does not say it.
    pub asks: Option<String>,
    /// Shells open beside the session.
    pub shells: usize,
    /// The permission mode its screen shows.
    pub screen_mode: Option<Mode>,
}

impl Session {
    /// What the session is doing.
    pub fn phase(&self) -> Phase {
        if self.saved().is_some() {
            return Phase::Stopped;
        }
        match &self.live {
            Some(live) => {
                match Phase::from_report(live.status.as_deref(), live.waiting_for.as_deref()) {
                    // The screen knows which kind of approval is open.
                    Phase::NeedsYou(_) if self.asks.is_some() => {
                        Phase::NeedsYou(self.asks.clone().unwrap_or_default())
                    }
                    // It runs but has not said what it does: its screen holds a
                    // question, such as which conversation to resume.
                    Phase::Other(_) if self.unreported() && self.asks.is_some() => {
                        Phase::NeedsYou(self.asks.clone().unwrap_or_default())
                    }
                    phase => phase,
                }
            }
            None if self.dead => Phase::Failed(self.exit),
            None => match &self.asks {
                Some(what) => Phase::NeedsYou(what.clone()),
                None => Phase::Starting,
            },
        }
    }

    /// Claude Code lists the session but has not reported a status for it yet.
    fn unreported(&self) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.status.as_deref().is_none_or(|s| s.trim().is_empty()))
    }

    /// `busy`, `idle`, `waiting`, ... as Claude Code calls it; `starting` before it
    /// reports anything; `failed` when the program exited with an error.
    pub fn status(&self) -> String {
        self.phase().word().to_string()
    }

    /// The permission mode: what the screen shows, else what the transcript last
    /// recorded (a dialog hides the line on the screen).
    pub fn mode(&self) -> Option<Mode> {
        self.screen_mode
            .or_else(|| self.stats.mode.as_deref().and_then(Mode::parse))
    }

    pub fn host_label(&self) -> &'static str {
        match self.host {
            Host::Managed { .. } => "managed",
            Host::Tmux { .. } => "tmux",
            Host::External => "external",
            Host::Saved { .. } => "",
        }
    }

    /// The id of its conversation when it is one that does not run and is remembered.
    pub fn saved(&self) -> Option<&str> {
        match &self.host {
            Host::Saved { id, .. } => Some(id),
            _ => None,
        }
    }

    /// The id and the directory of its conversation, once it is known.
    pub fn conversation(&self) -> Option<(&str, &str)> {
        match (&self.live, &self.host) {
            (Some(live), _) => Some((&live.session_id, &live.cwd)),
            (None, Host::Saved { id, .. }) => Some((id, &self.cwd)),
            _ => None,
        }
    }

    /// The tmux server, session and pane, when the session runs in tmux.
    pub fn tmux(&self, cfg: &Config) -> Option<(Tmux, &str, &str)> {
        match &self.host {
            Host::Managed { session, pane, .. } => Some((Tmux::managed(cfg), session, pane)),
            Host::Tmux {
                socket,
                session,
                pane,
            } => Some((Tmux::at(socket), session, pane)),
            Host::External | Host::Saved { .. } => None,
        }
    }

    pub fn tmux_session(&self) -> Option<&str> {
        match &self.host {
            Host::Managed { session, .. } | Host::Tmux { session, .. } => Some(session),
            Host::External | Host::Saved { .. } => None,
        }
    }

    pub fn is_manager(&self, cfg: &Config, state: &State) -> bool {
        if let (Some(id), Some(live)) = (&state.manager_session_id, &self.live)
            && *id == live.session_id
        {
            return true;
        }
        state
            .manager_dir(cfg)
            .is_some_and(|dir| dir.to_string_lossy() == self.cwd)
    }

    /// Milliseconds since the epoch of the last status change.
    pub fn last_change(&self) -> Option<u64> {
        if let Host::Saved { until, .. } = &self.host {
            return until.map(|seconds| seconds * 1000);
        }
        let live = self.live.as_ref()?;
        live.status_updated_at
            .or(live.updated_at)
            .or(Some(live.started_at))
    }
}

fn basename(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_string()
}

/// Find every session. Statistics are left empty; see [`StatsCache`].
pub fn discover(cfg: &Config) -> Vec<Session> {
    let managed = Tmux::managed(cfg);
    let own_socket = managed.socket_path();
    let own_socket = own_socket.canonicalize().unwrap_or(own_socket);
    let panes = managed.panes();
    let mut live = claude::live_sessions();
    // A pane can hold child sessions of the one the user sees: the oldest is the real one.
    live.sort_by_key(|l| l.started_at);

    let mut out: Vec<Session> = Vec::new();
    let mut used_panes: Vec<String> = Vec::new();
    for session in live {
        // Where the environment of the process cannot be read, a pane of the manager
        // that runs this very process says the same.
        let place = claude::proc_tmux(session.pid).or_else(|| {
            let pane = panes.iter().find(|p| p.pid == session.pid)?;
            Some((own_socket.clone(), pane.pane.clone()))
        });
        let host = match place {
            Some((socket, pane)) => {
                let socket = socket.canonicalize().unwrap_or(socket);
                if socket == own_socket {
                    match panes.iter().find(|p| p.pane == pane) {
                        // Claude Code started by hand in a shell beside a session: a
                        // session of its own, reached through the same tmux session.
                        Some(p) if p.shell => Host::Tmux {
                            socket,
                            session: p.session.clone(),
                            pane,
                        },
                        Some(p) => Host::Managed {
                            session: p.session.clone(),
                            pane,
                            server: p.server,
                        },
                        None => Host::External,
                    }
                } else if socket.exists() {
                    let name = session
                        .tmux
                        .as_deref()
                        .and_then(|t| t.split(':').next())
                        .map(str::to_string)
                        .or_else(|| {
                            let tmux = Tmux::at(&socket);
                            let out = tmux.run(["display-message", "-p", "-t", &pane, "#S"]);
                            out.ok().map(|s| s.trim().to_string())
                        });
                    match name {
                        Some(name) if !name.is_empty() => Host::Tmux {
                            socket,
                            session: name,
                            pane,
                        },
                        _ => Host::External,
                    }
                } else {
                    Host::External
                }
            }
            None => Host::External,
        };
        let key = match &host {
            Host::Managed { session, .. } => format!("managed:{session}"),
            Host::Tmux { socket, pane, .. } => format!("tmux:{}:{pane}", socket.display()),
            Host::External | Host::Saved { .. } => format!("pid:{}", session.pid),
        };
        if let Host::Managed { pane, .. } | Host::Tmux { pane, .. } = &host {
            let id = format!("{key}{pane}");
            if used_panes.contains(&id) {
                continue;
            }
            used_panes.push(id);
        }
        // Until a session has a topic, Claude Code calls it by made-up words
        // (`host-smooth-acorn`): the directory says more.
        let made_up = |name: &str| {
            session.name_source.as_deref() != Some("user")
                && name.split('-').count() >= 3
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        };
        let name = session
            .name
            .clone()
            .filter(|n| !n.trim().is_empty() && !made_up(n))
            .unwrap_or_else(|| basename(&session.cwd));
        out.push(Session {
            key,
            host,
            cwd: session.cwd.clone(),
            own_name: name.clone(),
            started: session.started_at,
            name,
            live: Some(session),
            stats: Stats::default(),
            dead: false,
            exit: None,
            asks: None,
            shells: 0,
            screen_mode: None,
        });
    }
    // Managed panes in which Claude Code has not reported yet (or something else runs).
    let shells = |session: &str| {
        panes
            .iter()
            .filter(|p| p.shell && p.session == session)
            .count()
    };
    for s in &mut out {
        if let Host::Managed { session, .. } = &s.host {
            s.shells = shells(session);
        }
    }
    for pane in panes.iter().filter(|p| !p.shell).cloned() {
        let key = format!("managed:{}", pane.session);
        if out.iter().any(|s| s.key == key) {
            continue;
        }
        out.push(Session {
            key,
            name: pane.session.clone(),
            own_name: pane.session.clone(),
            started: pane.created.max(0) as u64 * 1000,
            shells: shells(&pane.session),
            host: Host::Managed {
                session: pane.session,
                pane: pane.pane,
                server: pane.server,
            },
            live: None,
            cwd: pane.cwd,
            stats: Stats::default(),
            dead: pane.dead,
            exit: pane.exit.filter(|_| pane.dead),
            asks: None,
            screen_mode: None,
        });
    }
    let wanted = scope(cfg);
    out.retain(|s| wanted(&s.cwd));
    out
}

/// Tells whether the sessions of a directory are among the ones the configuration
/// wants to see (`only_dirs`).
pub fn scope(cfg: &Config) -> impl Fn(&str) -> bool + use<> {
    let real = |p: PathBuf| p.canonicalize().unwrap_or(p);
    let dirs: Vec<PathBuf> = cfg
        .only_dirs
        .iter()
        .map(|d| real(crate::config::expand(d)))
        .collect();
    move |cwd| {
        let inside = |cwd: PathBuf| dirs.iter().any(|dir| cwd.starts_with(dir));
        dirs.is_empty() || inside(real(PathBuf::from(cwd)))
    }
}

/// Fill in only the permission mode of every session, without the other numbers.
pub fn fill_modes(sessions: &mut [Session]) {
    for session in sessions.iter_mut() {
        let Some(live) = &session.live else { continue };
        session.stats.mode = claude::transcript_path(&live.session_id, &live.cwd)
            .and_then(|path| claude::tail_mode(&path));
    }
}

/// Read the screen of every session that runs in tmux, one tmux call per server:
/// the permission mode under the prompt, and what a session asks for where Claude
/// Code's report leaves that open (before it reports at all: trust question, login;
/// and which kind of approval a `permission prompt` is).
pub fn read_screens(cfg: &Config, sessions: &mut [Session]) {
    let mut servers: Vec<(Tmux, Vec<usize>)> = Vec::new();
    for (i, session) in sessions.iter_mut().enumerate() {
        session.asks = None;
        session.screen_mode = None;
        let Some((tmux, _, _)) = session.tmux(cfg) else {
            continue;
        };
        match servers.iter_mut().find(|(t, _)| *t == tmux) {
            Some((_, list)) => list.push(i),
            None => servers.push((tmux, vec![i])),
        }
    }
    for (tmux, list) in servers {
        let panes: Vec<String> = list
            .iter()
            .filter_map(|i| sessions[*i].tmux(cfg).map(|(_, _, pane)| pane.to_string()))
            .collect();
        let panes: Vec<&str> = panes.iter().map(String::as_str).collect();
        for (i, screen) in list.iter().zip(tmux.capture_many(&panes)) {
            let session = &mut sessions[*i];
            session.screen_mode = status::read_mode(&screen);
            let unclear = match session.phase() {
                Phase::Starting => true,
                Phase::NeedsYou(what) => what == "permission prompt",
                _ => session.unreported(),
            };
            if unclear {
                session.asks = status::read_screen(&screen).map(str::to_string);
            }
        }
    }
}

/// Put the sessions in the order of the tabs and give them the names the user
/// chose: the manager first, then the order the user made, then the rest, oldest
/// first, so a new session appears at the end like a new tab.
pub fn arrange(sessions: &mut [Session], cfg: &Config, state: &State) {
    for session in sessions.iter_mut() {
        if let Some(label) = state
            .labels
            .get(&session.key)
            .filter(|l| !l.trim().is_empty())
        {
            session.name = label.clone();
        }
    }
    sessions.sort_by_cached_key(|s| {
        // The ones that do not run follow, in the order they come in: that of the
        // tabs they had.
        if s.saved().is_some() {
            return (true, true, 0, 0, String::new());
        }
        let place = state.order.iter().position(|k| *k == s.key);
        (
            false,
            !s.is_manager(cfg, state),
            place.unwrap_or(usize::MAX),
            s.started,
            s.key.clone(),
        )
    });
}

/// The keys that can be moved, in the order shown: every session but the manager.
pub fn movable(sessions: &[Session], cfg: &Config, state: &State) -> Vec<String> {
    sessions
        .iter()
        .filter(|s| s.saved().is_none() && !s.is_manager(cfg, state))
        .map(|s| s.key.clone())
        .collect()
}

/// Forgets what is remembered about sessions that are gone: order, name, mute.
/// A session must be missing three looks in a row, so one failed look at tmux
/// does not cost a name.
#[derive(Default)]
pub struct Pruner {
    missing: HashMap<String, u8>,
}

impl Pruner {
    pub fn run(&mut self, sessions: &[Session]) {
        let known = State::load().known();
        self.missing.retain(|key, _| known.contains(key));
        let mut gone = Vec::new();
        for key in known {
            if sessions.iter().any(|s| s.key == key) {
                self.missing.remove(&key);
                continue;
            }
            let count = self.missing.entry(key.clone()).or_insert(0);
            *count += 1;
            if *count >= 3 {
                gone.push(key);
            }
        }
        if !gone.is_empty() {
            let _ = State::update(|state| gone.iter().for_each(|key| state.forget(key)));
            for key in gone {
                self.missing.remove(&key);
            }
        }
    }
}

/// A session in which Claude Code runs in `dir`. A second one must not continue
/// the same conversation.
pub fn running_in<'a>(sessions: &'a [Session], dir: &std::path::Path) -> Option<&'a Session> {
    let real = |p: &std::path::Path| p.canonicalize().unwrap_or(p.to_path_buf());
    let dir = real(dir);
    sessions
        .iter()
        .find(|s| s.live.is_some() && real(std::path::Path::new(&s.cwd)) == dir)
}

/// The session a tmux server calls `name`: how the keys of the bar say which
/// session they were pressed in.
pub fn find_in_tmux<'a>(
    sessions: &'a [Session],
    cfg: &Config,
    socket: &std::path::Path,
    name: &str,
) -> Result<&'a Session> {
    let real = |p: &std::path::Path| p.canonicalize().unwrap_or(p.to_path_buf());
    let wanted = real(socket);
    sessions
        .iter()
        .find(|s| match &s.host {
            Host::Managed { session, .. } => {
                real(&Tmux::managed(cfg).socket_path()) == wanted && session == name
            }
            Host::Tmux {
                socket, session, ..
            } => real(socket) == wanted && session == name,
            Host::External | Host::Saved { .. } => false,
        })
        .ok_or_else(|| anyhow::anyhow!("no session runs in tmux session '{name}'"))
}

/// Keeps transcript readers between refreshes, so each refresh reads only what is new.
#[derive(Default)]
pub struct StatsCache {
    trackers: HashMap<String, SessionTracker>,
}

impl StatsCache {
    pub fn fill(&mut self, sessions: &mut [Session]) {
        let mut seen = Vec::new();
        for session in sessions.iter_mut() {
            let Some((id, cwd)) = session.conversation() else {
                continue;
            };
            let id = id.to_string();
            if !self.trackers.contains_key(&id) {
                let Some(path) = claude::transcript_path(&id, cwd) else {
                    continue;
                };
                self.trackers.insert(id.clone(), SessionTracker::new(path));
            }
            if let Some(tracker) = self.trackers.get_mut(&id) {
                session.stats = tracker.update();
            }
            seen.push(id);
        }
        self.trackers.retain(|id, _| seen.contains(id));
    }
}

/// Find the session a user names on the command line: tmux session name, session
/// name, directory name, pid or the start of the session id.
pub fn find<'a>(sessions: &'a [Session], query: &str) -> Result<&'a Session> {
    let q = query.to_lowercase();
    let exact: Vec<&Session> = sessions
        .iter()
        .filter(|s| {
            s.tmux_session().is_some_and(|t| t.to_lowercase() == q)
                || s.name.to_lowercase() == q
                || s.own_name.to_lowercase() == q
                || basename(&s.cwd).to_lowercase() == q
                || s.live.as_ref().is_some_and(|l| l.pid.to_string() == q)
                || (q.len() >= 6 && s.conversation().is_some_and(|(id, _)| id.starts_with(&q)))
        })
        .collect();
    let matches = if exact.is_empty() {
        let fuzzy = |text: &str| text.to_lowercase().contains(&q);
        sessions
            .iter()
            .filter(|s| fuzzy(&s.name) || fuzzy(&s.cwd))
            .collect()
    } else {
        exact
    };
    match matches.as_slice() {
        [one] => Ok(one),
        [] => bail!("no session matches '{query}'"),
        many => {
            let names: Vec<String> = many
                .iter()
                .map(|s| format!("{} ({})", s.name, s.cwd))
                .collect();
            bail!("'{query}' matches several sessions: {}", names.join(", "))
        }
    }
}
