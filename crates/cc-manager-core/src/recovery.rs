//! Remembering the sessions until the user ends them.
//!
//! Every look at the sessions notes the ones that run in `sessions.json` in the state directory. One that
//! does not run any more stays noted, whatever ended it: a crash, a signal, a restart, a power cut. Only the
//! user takes it out, by closing it, by quitting Claude Code in it, or by telling the manager to forget it.
//! That has to be seen; whatever cannot be told is remembered.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::claude::{self, Stats};
use crate::config::{self, Config, State};
use crate::ops::{self, Start, StartOptions};
use crate::sessions::{self, Host, Session};
use crate::sys;
use crate::tmux::Tmux;

/// Seconds a session must be missing before it counts as lost, or as ended in another
/// terminal: a look can fail, a session can be on its way from one terminal to another,
/// and in a shutdown a shell outlives the Claude Code in it for a moment.
const SETTLE: u64 = 10;

/// Seconds between two saves when nothing changes. It bounds how wrong the time is at
/// which a session last ran, after the computer went down.
const EVERY: u64 = 60;

/// What is needed to start a session again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub session_id: String,
    pub cwd: String,
    pub name: String,
    /// The options Claude Code was started with, without the ones that choose the conversation.
    #[serde(default)]
    pub args: Vec<String>,
    /// The name the user gave it in the manager.
    #[serde(default)]
    pub label: Option<String>,
    /// Its place among the tabs.
    #[serde(default)]
    pub place: usize,
    /// Where it runs; nothing after a restart of the computer.
    #[serde(default)]
    pub run: Option<Run>,
    /// Since when it does not run, Unix seconds.
    #[serde(default)]
    pub gone: Option<u64>,
    /// It ended in order while its terminal stayed: ended by the user, if that lasts.
    #[serde(default)]
    pub left: bool,
}

/// Where a session runs, which tells one the user ended from one that was lost.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Run {
    pub pid: u32,
    /// The start time of the process, as Claude Code notes it.
    pub start: Option<String>,
    /// The process it was started from: the shell of a terminal.
    pub parent: u32,
    /// Its pane in the manager's own tmux server, and the process of that server.
    pub pane: Option<String>,
    pub server: u32,
}

/// What became of a session that is not among the running ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// The user ended it.
    Closed,
    /// It ended in order and its terminal is still there.
    Left,
    /// It has its place still: it failed, it starts, or it was overlooked.
    There,
    /// Nobody can tell.
    Unknown,
}

impl Saved {
    /// The name its tab had: the one the user gave it, else Claude Code's.
    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }

    /// Whether this one runs where `old` ran: `/clear` and `/resume` put another
    /// conversation in the place of the one before.
    fn replaces(&self, old: &Saved) -> bool {
        let (Some(new), Some(old)) = (&self.run, &old.run) else {
            return false;
        };
        let same_pane = new.pane.is_some() && new.pane == old.pane && new.server == old.server;
        same_pane || (new.pid != 0 && new.pid == old.pid && new.start == old.start)
    }

    /// Whether it ends right now, or has ended and it is not settled what that means.
    fn is_going(&self) -> bool {
        // Without its tmux server a session has no terminal.
        let bereft = |run: &Run| run.pane.is_some() && !sys::alive(run.server);
        self.gone.is_some() || self.run.as_ref().is_some_and(bereft)
    }

    /// Whether it has the pane of this session.
    fn is_in(&self, session: &Session) -> bool {
        match (&session.host, &self.run) {
            (Host::Managed { pane, server, .. }, Some(run)) => {
                run.pane.as_ref() == Some(pane) && run.server == *server
            }
            _ => false,
        }
    }

    /// A row for the list of sessions.
    pub fn row(&self) -> Session {
        Session {
            key: format!("saved:{}", self.session_id),
            host: Host::Saved {
                id: self.session_id.clone(),
                until: self.gone,
            },
            live: None,
            cwd: self.cwd.clone(),
            name: self.title().to_string(),
            own_name: self.name.clone(),
            started: 0,
            stats: Stats::default(),
            dead: false,
            exit: None,
            asks: None,
            shells: 0,
            screen_mode: None,
        }
    }

    /// How it is started again: in its directory, on the conversation it had, under the
    /// name it had, in Claude Code and in Remote Control too.
    pub(crate) fn options(&self, cfg: &Config, size: Option<(u16, u16)>) -> StartOptions {
        // Nothing was said in it yet: there is no conversation to resume, so the
        // tab comes back with a new one.
        let said = claude::transcript_path(&self.session_id, &self.cwd).is_some_and(|f| f.exists());
        // The configured arguments are added again when it starts.
        let own = cfg.default_args.len();
        let extra = match self.args.get(..own) {
            Some(first) if first == &cfg.default_args[..] => self.args[own..].to_vec(),
            _ => self.args.clone(),
        };
        StartOptions {
            cwd: PathBuf::from(&self.cwd),
            start: match said {
                true => Start::Resume(self.session_id.clone()),
                false => Start::New,
            },
            extra_args: extra,
            title: Some(self.title().to_string()),
            size,
            ..StartOptions::default()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// The boot the sessions were last seen in.
    pub boot: String,
    /// When the list was last saved, Unix seconds.
    pub saved_at: u64,
    /// The sessions that run, and the ones of which it is not settled yet that they do not.
    pub open: Vec<Saved>,
    /// Not running, and not ended by the user.
    pub lost: Vec<Saved>,
    /// Processes of sessions the user has ended, until they are gone.
    pub ended: Vec<u32>,
}

/// What became of the remembered sessions that were started again.
#[derive(Debug, Default)]
pub struct Restored {
    /// The names of the sessions that were started.
    pub started: Vec<String>,
    /// Their keys in the list of sessions, in the same order.
    pub keys: Vec<String>,
    /// Name and reason of the ones that could not be.
    pub failed: Vec<(String, String)>,
}

impl Restored {
    pub fn summary(&self) -> String {
        let mut text = match self.started.len() {
            0 => "no session was brought back".to_string(),
            1 => "brought back 1 session".to_string(),
            n => format!("brought back {n} sessions"),
        };
        for (name, reason) in &self.failed {
            text.push_str(&format!("; {name}: {reason}"));
        }
        text
    }
}

fn now() -> u64 {
    crate::notify::unix_now()
}

fn file() -> PathBuf {
    config::state_dir().join("sessions.json")
}

impl Record {
    pub fn load() -> Record {
        fs::read_to_string(file())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// Changes the saved list. The dashboard, the watcher, the bar and the commands all
    /// write it, so it is read, changed and written under a lock.
    fn change<T>(edit: impl FnOnce(&mut Record) -> T) -> Result<T> {
        config::locked("sessions.lock", || {
            let text = fs::read_to_string(file()).ok();
            let read = text.as_deref().map(serde_json::from_str::<Record>);
            if let Some(Err(_)) = &read {
                // It is not ours to throw away: something may be left in it.
                fs::rename(file(), file().with_extension("json.bad"))?;
            }
            let mut record = read.and_then(|read| read.ok()).unwrap_or_default();
            let before = record.clone();
            let out = edit(&mut record);
            let due = !record.open.is_empty() && now().abs_diff(record.saved_at) >= EVERY;
            if record != before || due {
                record.saved_at = now();
                config::write_durably(&file(), &serde_json::to_string_pretty(&record)?)?;
            }
            Ok(out)
        })
    }

    /// Takes in the sessions that run at `now`, in the order of their tabs, in the boot
    /// `boot`. `fate` tells what became of one that is not among them.
    pub fn update(
        &mut self,
        now: u64,
        boot: &str,
        mut running: Vec<Saved>,
        fate: impl Fn(&Saved) -> Fate,
    ) {
        // The computer went down: that was nobody's choice, and the processes and panes
        // of another boot say nothing in this one.
        if !self.boot.is_empty() && !boot.is_empty() && self.boot != boot {
            for mut session in std::mem::take(&mut self.open) {
                session.gone.get_or_insert(self.saved_at);
                self.lose(session);
            }
            for session in &mut self.lost {
                session.run = None;
            }
        }
        if !boot.is_empty() {
            self.boot = boot.to_string();
        }
        let mut places: HashMap<String, usize> = (self.open.iter().chain(&self.lost))
            .map(|session| (session.session_id.clone(), session.place))
            .collect();
        let runs = |session: &Saved| running.iter().any(|r| r.session_id == session.session_id);
        let mut missing = Vec::new();
        for mut session in std::mem::take(&mut self.open) {
            if runs(&session) {
                continue;
            }
            if let Some(new) = running.iter().find(|r| r.replaces(&session)) {
                places.insert(new.session_id.clone(), session.place);
                continue;
            }
            match fate(&session) {
                Fate::Closed => continue,
                Fate::There => (session.gone, session.left) = (None, false),
                fate => {
                    // How it ended shows at the first look without it, not later.
                    session.left = fate == Fate::Left && (session.gone.is_none() || session.left);
                    let gone = *session.gone.get_or_insert(now);
                    if now.abs_diff(gone) >= SETTLE {
                        if !session.left {
                            self.lose(session);
                        }
                        continue;
                    }
                }
            }
            missing.push(session);
        }
        for mut session in std::mem::take(&mut self.lost) {
            if runs(&session) {
                continue;
            }
            // Its tmux server did not answer for a while, and does again.
            if session.run.is_some() && fate(&session) == Fate::There {
                session.gone = None;
                missing.push(session);
            } else {
                self.lost.push(session);
            }
        }
        // The tabs give the order. One that does not run stays behind the one it
        // followed, so that sessions that go one by one come back in their old order.
        let mut order: Vec<String> = running.iter().map(|s| s.session_id.clone()).collect();
        let mut others: Vec<&Saved> = missing.iter().chain(&self.lost).collect();
        others.sort_by_key(|session| session.place);
        for session in others {
            let before = |id: &String| places.get(id).is_some_and(|p| *p <= session.place);
            let at = order.iter().rposition(before).map_or(0, |i| i + 1);
            order.insert(at, session.session_id.clone());
        }
        for session in (running.iter_mut())
            .chain(&mut missing)
            .chain(&mut self.lost)
        {
            let place = order.iter().position(|id| *id == session.session_id);
            session.place = place.unwrap_or(order.len());
        }
        running.append(&mut missing);
        running.sort_by_key(|session| session.place);
        self.open = running;
        self.lost.sort_by_key(|session| session.place);
    }

    /// Notes a session as lost, once.
    fn lose(&mut self, mut session: Saved) {
        session.left = false;
        self.lost
            .retain(|lost| lost.session_id != session.session_id);
        self.lost.push(session);
    }
}

/// What became of a session that is not among the running ones. `roll_call` asks the
/// manager's tmux server who is there.
fn fate(session: &Saved, roll_call: impl Fn() -> Option<(u32, Vec<String>)>) -> Fate {
    let Some(run) = &session.run else {
        return Fate::Unknown;
    };
    if let Some(pane) = &run.pane {
        // A pane whose program fails or is killed stays (`remain-on-exit failed`). One
        // that is gone from the same server was closed, or Claude Code was quit in it.
        // Without that server it could be anything.
        let answer = sys::alive(run.server).then(roll_call).flatten();
        return match answer {
            Some((server, panes)) if server == run.server => match panes.contains(pane) {
                true => Fate::There,
                false => Fate::Closed,
            },
            _ => Fate::Unknown,
        };
    }
    if sys::same_process(run.pid, run.start.as_deref()) {
        return Fate::There;
    }
    match !claude::listed(run.pid) && sys::alive(run.parent) {
        true => Fate::Left,
        false => Fate::Unknown,
    }
}

/// The sessions that run, in the order of their tabs, as they are saved.
fn running(cfg: &Config, state: &State, list: &[Session], record: &Record) -> Vec<Saved> {
    let mut ordered = list.to_vec();
    sessions::arrange(&mut ordered, cfg, state);
    let mut out: Vec<Saved> = Vec::new();
    // The manager is left out: it has its own way of starting.
    for session in ordered.iter().filter(|s| !s.is_manager(cfg, state)) {
        let Some(live) = &session.live else { continue };
        // Two terminals on one conversation are one session to start again. One the
        // user has ended takes a moment to go.
        if out.iter().any(|s| s.session_id == live.session_id) || record.ended.contains(&live.pid) {
            continue;
        }
        let known = (record.open.iter()).find(|s| s.session_id == live.session_id);
        // The list was made a moment ago: what has ended since is not taken in.
        if known.is_none() && !sys::same_process(live.pid, live.proc_start.as_deref()) {
            continue;
        }
        let place = match &session.host {
            Host::Managed { pane, server, .. } => Some((pane.clone(), *server)),
            _ => None,
        };
        let noted = known.and_then(|known| known.run.as_ref());
        // In the manager a session is its pane. One that is seen without it has lost its
        // terminal and is about to end: the pane tells what that means, and neither its
        // place among the tabs nor its name there can be seen any more.
        let has_pane = |run: &Run| run.pane.is_some() && (run.pid == 0 || run.pid == live.pid);
        if place.is_none() && noted.is_some_and(has_pane) {
            continue;
        }
        let run = match noted {
            Some(run) if run.pid == live.pid && run.pane.is_some() == place.is_some() => {
                run.clone()
            }
            _ => Run {
                pid: live.pid,
                start: live.proc_start.clone(),
                parent: sys::parent(live.pid).unwrap_or(0),
                server: place.as_ref().map_or(0, |(_, server)| *server),
                pane: place.map(|(pane, _)| pane),
            },
        };
        out.push(Saved {
            session_id: live.session_id.clone(),
            cwd: session.cwd.clone(),
            name: session.own_name.clone(),
            args: claude::launch_args(live.pid)
                .or_else(|| known.map(|known| known.args.clone()))
                .unwrap_or_default(),
            label: state.labels.get(&session.key).cloned(),
            place: 0,
            run: Some(run),
            gone: None,
            left: false,
        });
    }
    out
}

/// Notes the sessions that run now and returns the ones that do not and are remembered,
/// in the order of the tabs they had.
pub fn observe(cfg: &Config, state: &State, list: &[Session]) -> Vec<Saved> {
    let managed = Tmux::managed(cfg);
    let manager = state.manager_dir(cfg);
    let is_manager = |session: &Saved| {
        state.manager_session_id.as_ref() == Some(&session.session_id)
            || manager.as_ref().is_some_and(|dir| *dir == *session.cwd)
    };
    let lost = Record::change(|record| {
        record.ended.retain(|pid| sys::alive(*pid));
        let running = running(cfg, state, list, record);
        // Asked once a look at most, and only when a session of that server is missing.
        let answer = OnceCell::new();
        let roll_call = || answer.get_or_init(|| managed.roll_call()).clone();
        record.update(now(), &sys::boot_id(), running, |session| {
            fate(session, roll_call)
        });
        record.open.retain(|session| !is_manager(session));
        record.lost.retain(|session| !is_manager(session));
        record.lost.clone()
    });
    // What the end of its last session means is settled: the server is not needed.
    if !(list.iter()).any(|s| matches!(s.host, Host::Managed { .. })) {
        managed.end_when_empty();
    }
    let Ok(mut lost) = lost else {
        return self::lost(cfg);
    };
    let wanted = sessions::scope(cfg);
    lost.retain(|session| wanted(&session.cwd));
    lost
}

/// The sessions that do not run and are remembered, as of the last look.
pub fn lost(cfg: &Config) -> Vec<Saved> {
    let wanted = sessions::scope(cfg);
    let mut lost = Record::load().lost;
    lost.retain(|session| wanted(&session.cwd));
    lost
}

/// Looks at the sessions and notes them. Returns the ones that run, and a row for every
/// one that does not and is remembered.
pub fn look(cfg: &Config) -> Vec<Session> {
    let mut list = sessions::discover(cfg);
    let lost = observe(cfg, &State::load(), &list);
    list.extend(lost.iter().map(Saved::row));
    list
}

/// [`look`], again and again until it is settled what became of every session that has
/// just gone, which takes a few seconds at most.
pub fn look_until_settled(cfg: &Config) -> Vec<Session> {
    let patience = Instant::now() + Duration::from_secs(SETTLE + 2);
    loop {
        let list = look(cfg);
        if !Record::load().open.iter().any(Saved::is_going) || Instant::now() > patience {
            return list;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// The user has ended this session: it is not remembered any longer.
pub fn ended(session: &Session) -> Result<()> {
    let live = session.live.as_ref();
    let is_it = |saved: &Saved| {
        live.is_some_and(|live| live.session_id == saved.session_id) || saved.is_in(session)
    };
    Record::change(|record| {
        // Until its process is gone, it would be taken for one that has just started.
        record.ended.extend(live.map(|live| live.pid));
        record.open.retain(|saved| !is_it(saved));
        record.lost.retain(|saved| !is_it(saved));
    })
}

/// This conversation was ended to be started elsewhere, which failed.
pub fn not_moved(session_id: &str) -> Result<()> {
    Record::change(|record| {
        if let Some(at) = (record.open.iter()).position(|s| s.session_id == session_id) {
            let mut session = record.open.remove(at);
            session.gone.get_or_insert(now());
            session.run = None;
            record.lose(session);
        }
    })
}

/// What is remembered of the session in this pane.
pub fn of(session: &Session) -> Option<Saved> {
    let mut open = Record::load().open.into_iter();
    open.find(|saved| saved.is_in(session))
}

/// Forgets sessions that do not run, the ones with these ids or all; their conversations
/// stay on disk.
pub fn forget(cfg: &Config, ids: Option<&[String]>) -> Result<usize> {
    let wanted = sessions::scope(cfg);
    Record::change(|record| {
        let before = record.lost.len();
        record.lost.retain(|session| match ids {
            Some(ids) => !ids.contains(&session.session_id),
            None => !wanted(&session.cwd),
        });
        before - record.lost.len()
    })
}

/// Starts sessions again that are remembered and do not run, each in its directory and
/// on the conversation it had: the ones with these ids, or all of them. One whose
/// program has failed gets it back in the pane it has.
pub fn restore(
    cfg: &Config,
    exe: &Path,
    size: Option<(u16, u16)>,
    ids: Option<&[String]>,
) -> Result<Restored> {
    // Two at the same time would start every session twice.
    config::locked("restore.lock", || {
        let list = look(cfg);
        let failed = |saved: &Saved| list.iter().find(|s| s.dead && saved.is_in(s));
        let wanted = sessions::scope(cfg);
        let record = Record::load();
        let mut todo: Vec<Saved> = record.lost;
        todo.extend(record.open.into_iter().filter(|s| failed(s).is_some()));
        todo.retain(|saved| match ids {
            Some(ids) => ids.contains(&saved.session_id),
            None => wanted(&saved.cwd),
        });
        // In the order the tabs had.
        todo.sort_by_key(|session| session.place);
        let mut done = Restored::default();
        for saved in todo {
            let name = saved.title().to_string();
            let key = match failed(&saved) {
                Some(session) => ops::restart(cfg, session).map(|()| session.key.clone()),
                None => bring_back(cfg, exe, size, &saved),
            };
            match key {
                Ok(key) => {
                    done.started.push(name);
                    done.keys.push(key);
                }
                // It stays remembered.
                Err(error) => done.failed.push((name, error.to_string())),
            }
        }
        Ok(done)
    })
}

/// Starts a lost session in a tab of its own. Returns the key of the session.
fn bring_back(cfg: &Config, exe: &Path, size: Option<(u16, u16)>, saved: &Saved) -> Result<String> {
    if !Path::new(&saved.cwd).is_dir() {
        anyhow::bail!("its directory is gone");
    }
    let name = ops::start(cfg, exe, &saved.options(cfg, size))?;
    let key = format!("managed:{name}");
    State::update(|state| {
        state.order.retain(|k| *k != key);
        state.order.push(key.clone());
        if let Some(label) = &saved.label {
            state.labels.insert(key.clone(), label.clone());
        }
    })?;
    let panes = Tmux::managed(cfg).panes();
    let Some(pane) = panes.into_iter().find(|p| p.session == name && !p.shell) else {
        anyhow::bail!("it ended at once");
    };
    // It is open again, in this pane, also before Claude Code reports it, and also if
    // it never does.
    Record::change(|record| {
        let Some(at) = (record.lost.iter()).position(|s| s.session_id == saved.session_id) else {
            return;
        };
        let mut session = record.lost.remove(at);
        session.gone = None;
        session.run = Some(Run {
            pane: Some(pane.pane),
            server: pane.server,
            ..Run::default()
        });
        record.open.push(session);
    })?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A session in pane `%<number>` of the tmux server 100.
    fn managed(id: &str, number: u32) -> Saved {
        Saved {
            run: Some(Run {
                pid: 1000 + number,
                start: Some("1".into()),
                parent: 100,
                pane: Some(format!("%{number}")),
                server: 100,
            }),
            ..elsewhere(id, number)
        }
    }

    /// A session in another terminal.
    fn elsewhere(id: &str, number: u32) -> Saved {
        Saved {
            session_id: id.into(),
            cwd: format!("/work/{id}"),
            name: id.into(),
            args: Vec::new(),
            label: None,
            place: 0,
            run: Some(Run {
                pid: 1000 + number,
                start: Some("1".into()),
                parent: 50,
                pane: None,
                server: 0,
            }),
            gone: None,
            left: false,
        }
    }

    fn ids(sessions: &[Saved]) -> Vec<&str> {
        sessions.iter().map(|s| s.session_id.as_str()).collect()
    }

    /// Three sessions that were seen running at second 1000 of boot 1.
    fn three() -> Record {
        let mut record = Record::default();
        let all = vec![managed("a", 1), managed("b", 2), managed("c", 3)];
        record.update(1000, "boot-1", all, |_| unreachable!());
        record.saved_at = 1000;
        record
    }

    #[test]
    fn a_session_the_user_ended_is_forgotten() {
        let mut record = three();
        record.update(
            1002,
            "boot-1",
            vec![managed("a", 1), managed("c", 3)],
            |s| {
                assert_eq!(s.session_id, "b");
                Fate::Closed
            },
        );
        assert_eq!(ids(&record.open), ["a", "c"]);
        assert!(record.lost.is_empty());
    }

    /// What a shutdown looks like: the sessions go one after another while somebody
    /// looks, then the tmux server, then the computer.
    #[test]
    fn a_shutdown_loses_no_session() {
        let mut record = three();
        record.update(
            1001,
            "boot-1",
            vec![managed("b", 2), managed("c", 3)],
            |_| Fate::There,
        );
        record.update(1002, "boot-1", vec![managed("c", 3)], |_| Fate::There);
        record.update(1003, "boot-1", Vec::new(), |_| Fate::Unknown);
        assert!(record.lost.is_empty());
        record.update(1100, "boot-2", Vec::new(), |_| Fate::Unknown);
        assert_eq!(ids(&record.lost), ["a", "b", "c"]);
        assert_eq!(record.lost[0].gone, Some(1003));
        assert!(record.open.is_empty());
        // Another boot, and another one, before anybody asks for them.
        record.update(1200, "boot-3", Vec::new(), |_| Fate::Unknown);
        record.update(1300, "boot-4", Vec::new(), |_| Fate::Unknown);
        assert_eq!(ids(&record.lost), ["a", "b", "c"]);
    }

    #[test]
    fn a_power_cut_loses_no_session() {
        let mut record = three();
        // One of them was started again by hand before the first look.
        record.update(5000, "boot-2", vec![managed("b", 1)], |_| Fate::Unknown);
        assert_eq!(ids(&record.open), ["b"]);
        assert_eq!(ids(&record.lost), ["a", "c"]);
        // The last save says until when they ran. Their panes were of the other boot.
        assert_eq!(record.lost[0].gone, Some(1000));
        assert!(record.lost.iter().all(|s| s.run.is_none()));
        // One that comes back is not lost any more.
        record.update(
            5002,
            "boot-2",
            vec![managed("b", 1), managed("c", 2)],
            |_| Fate::Unknown,
        );
        assert_eq!(ids(&record.open), ["b", "c"]);
        assert_eq!(ids(&record.lost), ["a"]);
    }

    #[test]
    fn a_crash_loses_no_session_and_a_failed_look_shows_none() {
        let mut record = three();
        record.update(1002, "boot-1", Vec::new(), |_| Fate::Unknown);
        assert_eq!(ids(&record.open), ["a", "b", "c"]);
        assert!(record.lost.is_empty());
        // The look had failed: they are all there.
        let all = vec![managed("a", 1), managed("b", 2), managed("c", 3)];
        record.update(1004, "boot-1", all, |_| unreachable!());
        assert!(record.open.iter().all(|s| s.gone.is_none()));
        // tmux has crashed.
        record.update(1006, "boot-1", Vec::new(), |_| Fate::Unknown);
        record.update(1006 + SETTLE - 1, "boot-1", Vec::new(), |_| Fate::Unknown);
        assert!(record.lost.is_empty());
        record.update(1006 + SETTLE, "boot-1", Vec::new(), |_| Fate::Unknown);
        assert_eq!(ids(&record.lost), ["a", "b", "c"]);
        assert_eq!(record.lost[0].gone, Some(1006));
        // The same server answers after all, and has the pane of one of them.
        record.update(1100, "boot-1", Vec::new(), |s| {
            match s.session_id.as_str() {
                "b" => Fate::There,
                // Seen as closed now, it is still not taken away: it was lost before.
                _ => Fate::Closed,
            }
        });
        assert_eq!(ids(&record.open), ["b"]);
        assert_eq!(ids(&record.lost), ["a", "c"]);
    }

    #[test]
    fn a_failed_session_keeps_its_place_until_it_is_closed() {
        let mut record = three();
        for second in 0..100 {
            let rest = vec![managed("a", 1), managed("c", 3)];
            record.update(1002 + second, "boot-1", rest, |_| Fate::There);
        }
        assert_eq!(ids(&record.open), ["a", "b", "c"]);
        assert!(record.lost.is_empty());
    }

    #[test]
    fn another_conversation_in_the_same_place_replaces_the_one_before() {
        let mut record = three();
        // `/clear` in a tab, and in another terminal.
        record.update(
            1002,
            "boot-1",
            vec![managed("a", 1), managed("new", 2), managed("c", 3)],
            |_| unreachable!(),
        );
        assert_eq!(ids(&record.open), ["a", "new", "c"]);
        let mut record = Record::default();
        record.update(1000, "boot-1", vec![elsewhere("x", 7)], |_| unreachable!());
        record.update(1002, "boot-1", vec![elsewhere("y", 7)], |_| unreachable!());
        assert_eq!(ids(&record.open), ["y"]);
        // The same pane number in the tmux server of after a crash is another place.
        let mut record = three();
        let mut other = managed("other", 2);
        other.run.as_mut().unwrap().server = 200;
        other.run.as_mut().unwrap().pid = 2000;
        record.update(1002, "boot-1", vec![other], |_| Fate::Unknown);
        assert_eq!(ids(&record.open), ["a", "b", "c", "other"]);
    }

    #[test]
    fn in_another_terminal_only_a_lasting_shell_says_that_it_was_ended() {
        let seen = || {
            let mut record = Record::default();
            record.update(1000, "boot-1", vec![elsewhere("x", 7)], |_| unreachable!());
            record
        };
        // Quit in its shell.
        let mut record = seen();
        record.update(1002, "boot-1", Vec::new(), |_| Fate::Left);
        assert_eq!(ids(&record.open), ["x"]);
        record.update(1002 + SETTLE, "boot-1", Vec::new(), |_| Fate::Left);
        assert!(record.open.is_empty() && record.lost.is_empty());
        // The shell went a moment after it, as in a shutdown.
        let mut record = seen();
        record.update(1002, "boot-1", Vec::new(), |_| Fate::Left);
        record.update(1004, "boot-1", Vec::new(), |_| Fate::Unknown);
        record.update(1002 + SETTLE, "boot-1", Vec::new(), |_| Fate::Unknown);
        assert_eq!(ids(&record.lost), ["x"]);
        // It crashed; the next Claude Code cleans up behind it, which says nothing.
        let mut record = seen();
        record.update(1002, "boot-1", Vec::new(), |_| Fate::Unknown);
        record.update(1004, "boot-1", Vec::new(), |_| Fate::Left);
        record.update(1002 + SETTLE, "boot-1", Vec::new(), |_| Fate::Left);
        assert_eq!(ids(&record.lost), ["x"]);
    }

    #[test]
    fn the_order_of_the_tabs_lasts() {
        let mut record = Record::default();
        let tabs = |names: &[(&str, u32)]| -> Vec<Saved> {
            names.iter().map(|(id, n)| managed(id, *n)).collect()
        };
        let four = [("a", 1), ("b", 2), ("c", 3), ("d", 4)];
        record.update(1000, "boot-1", tabs(&four), |_| unreachable!());
        // They go one by one, the first ones first.
        record.update(1001, "boot-1", tabs(&[("c", 3), ("d", 4)]), |_| Fate::There);
        record.update(1002, "boot-1", tabs(&[("d", 4)]), |_| Fate::There);
        assert_eq!(ids(&record.open), ["a", "b", "c", "d"]);
        // Tabs that are moved take the others with them, and it stays that way.
        for _ in 0..3 {
            let moved = tabs(&[("d", 4), ("a", 1)]);
            record.update(1003, "boot-1", moved, |_| Fate::There);
            assert_eq!(ids(&record.open), ["d", "a", "b", "c"]);
        }
        let places: Vec<usize> = record.open.iter().map(|s| s.place).collect();
        assert_eq!(places, [0, 1, 2, 3]);
        // After a restart something new is open already.
        record.update(2000, "boot-2", tabs(&[("new", 1)]), |_| Fate::Unknown);
        assert_eq!(ids(&record.lost), ["d", "a", "b", "c"]);
        assert_eq!(record.open[0].place, 4);
    }

    #[test]
    fn a_missing_boot_id_loses_nothing() {
        let mut record = three();
        let all = vec![managed("a", 1), managed("b", 2), managed("c", 3)];
        record.update(1002, "", all, |_| unreachable!());
        assert_eq!(record.boot, "boot-1");
        assert!(record.lost.is_empty());
    }

    /// The list as version 0.3.0 wrote it.
    #[test]
    fn an_older_list_is_read() {
        let text = r#"{"boot": "boot-1", "open": [{"session_id": "a", "cwd": "/work/a", "name": "a",
            "args": ["--name", "a"], "label": null, "place": 3}], "lost": []}"#;
        let mut record: Record = serde_json::from_str(text).unwrap();
        // Nothing is known of where it ran, so nobody can tell what became of it.
        record.update(1000, "boot-1", Vec::new(), |s| fate(s, || None));
        assert_eq!(ids(&record.open), ["a"]);
        record.update(1000 + SETTLE, "boot-1", Vec::new(), |s| fate(s, || None));
        assert_eq!(ids(&record.lost), ["a"]);
        assert_eq!(record.lost[0].args, ["--name", "a"]);
    }

    #[test]
    fn a_pane_tells_what_became_of_its_session() {
        // This process stands in for the tmux server: it runs.
        let server = std::process::id();
        let mut session = managed("a", 1);
        session.run.as_mut().unwrap().server = server;
        let with = |panes: &[&str]| {
            let panes: Vec<String> = panes.iter().map(|p| p.to_string()).collect();
            fate(&session, || Some((server, panes.clone())))
        };
        assert_eq!(with(&["%1", "%2"]), Fate::There);
        assert_eq!(with(&["%2", "%11"]), Fate::Closed);
        assert_eq!(with(&[]), Fate::Closed);
        // No answer, or that of another server, says nothing.
        assert_eq!(fate(&session, || None), Fate::Unknown);
        let other = || Some((server + 1, Vec::new()));
        assert_eq!(fate(&session, other), Fate::Unknown);
        session.run = None;
        assert_eq!(fate(&session, || unreachable!()), Fate::Unknown);
    }
}
