//! Bringing sessions back after the computer went down.
//!
//! Every time the sessions are looked at, the ones that run are written to `sessions.json` in the state
//! directory, with the boot they were seen in. When the file is from an earlier boot, what it lists as
//! open did not end by anyone's choice: those sessions are kept as lost until they run again, are brought
//! back, or are forgotten.

use std::fs;
use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::claude;
use crate::config::{self, Config, State};
use crate::ops::{self, Start, StartOptions};
use crate::sessions::Session;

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
}

impl Saved {
    /// The name its tab had: the one the user gave it, else Claude Code's.
    pub fn title(&self) -> &str {
        self.label.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// The boot the sessions were last seen in.
    pub boot: String,
    pub open: Vec<Saved>,
    /// Open when the computer went down, and not running since.
    pub lost: Vec<Saved>,
}

/// What became of the lost sessions when they were brought back.
#[derive(Debug, Default)]
pub struct Restored {
    /// The tab names of the sessions that were started.
    pub started: Vec<String>,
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

fn file() -> PathBuf {
    config::state_dir().join("sessions.json")
}

/// A new one for every start of the computer.
fn boot_id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|id| id.trim().to_string())
        .unwrap_or_default()
}

impl Record {
    pub fn load() -> Record {
        fs::read_to_string(file())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save(&self) -> Result<()> {
        let file = file();
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        // Written whole or not at all: a power cut is what this file is for.
        let part = file.with_extension(format!("json.{}", std::process::id()));
        fs::write(&part, serde_json::to_string_pretty(self)?)?;
        fs::rename(&part, &file)?;
        Ok(())
    }

    /// Takes in what runs now, in the boot `boot`.
    pub fn update(&mut self, boot: &str, running: Vec<Saved>) {
        if !self.boot.is_empty() && !boot.is_empty() && self.boot != boot {
            for session in std::mem::take(&mut self.open) {
                if !self
                    .lost
                    .iter()
                    .any(|lost| lost.session_id == session.session_id)
                {
                    self.lost.push(session);
                }
            }
        }
        if !boot.is_empty() {
            self.boot = boot.to_string();
        }
        self.lost.retain(|lost| {
            !running
                .iter()
                .any(|session| session.session_id == lost.session_id)
        });
        self.open = running;
    }
}

/// Notes the sessions that run now and returns the lost ones. The manager is left out: it has its own
/// way of starting.
pub fn observe(cfg: &Config, state: &State, sessions: &[Session]) -> Vec<Saved> {
    let mut ordered = sessions.to_vec();
    crate::sessions::arrange(&mut ordered, cfg, state);
    let mut running: Vec<Saved> = ordered
        .iter()
        .enumerate()
        .filter(|(_, session)| !session.is_manager(cfg, state))
        .filter_map(|(place, session)| {
            let live = session.live.as_ref()?;
            Some(Saved {
                session_id: live.session_id.clone(),
                cwd: session.cwd.clone(),
                name: session.own_name.clone(),
                args: claude::launch_args(live.pid),
                label: state.labels.get(&session.key).cloned(),
                place,
            })
        })
        .collect();
    running.sort_by(|a, b| a.session_id.cmp(&b.session_id));
    running.dedup_by(|a, b| a.session_id == b.session_id);
    let mut record = Record::load();
    let before = record.clone();
    record.update(&boot_id(), running);
    if record != before {
        let _ = record.save();
    }
    record.lost
}

/// Forgets the lost sessions; their conversations stay on disk.
pub fn forget() -> Result<usize> {
    let mut record = Record::load();
    let count = record.lost.len();
    if count > 0 {
        record.lost.clear();
        record.save()?;
    }
    Ok(count)
}

/// Starts every lost session again in its directory, on the conversation it had.
pub fn restore(cfg: &Config, exe: &std::path::Path, size: Option<(u16, u16)>) -> Result<Restored> {
    let mut record = Record::load();
    let mut done = Restored::default();
    let mut kept = Vec::new();
    // In the order the tabs had.
    record.lost.sort_by_key(|session| session.place);
    for session in std::mem::take(&mut record.lost) {
        let cwd = PathBuf::from(&session.cwd);
        if !cwd.is_dir() {
            done.failed
                .push((session.title().to_string(), "its directory is gone".into()));
            continue;
        }
        // Nothing was said in it yet: there is no conversation to resume, so the
        // tab comes back with a new one.
        let unsaid = claude::transcript_path(&session.session_id, &session.cwd)
            .is_none_or(|file| !file.exists());
        // The configured arguments are added again when it starts.
        let own = cfg.default_args.len();
        let extra = if session.args.len() >= own && session.args[..own] == cfg.default_args[..] {
            session.args[own..].to_vec()
        } else {
            session.args.clone()
        };
        let options = StartOptions {
            cwd,
            start: match unsaid {
                true => Start::New,
                false => Start::Resume(session.session_id.clone()),
            },
            extra_args: extra,
            // Under the name it had, in Claude Code and in Remote Control too.
            title: Some(session.title().to_string()),
            size,
            ..StartOptions::default()
        };
        match ops::start(cfg, exe, &options) {
            Ok(name) => {
                let key = format!("managed:{name}");
                State::update(|state| {
                    state.order.retain(|k| *k != key);
                    state.order.push(key.clone());
                    if let Some(label) = &session.label {
                        state.labels.insert(key, label.clone());
                    }
                })?;
                done.started.push(session.title().to_string())
            }
            Err(error) => {
                done.failed
                    .push((session.title().to_string(), error.to_string()));
                kept.push(session);
            }
        }
    }
    // What was started is no longer lost, even before Claude Code reports it as running.
    record.lost = kept;
    record.save()?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: &str) -> Saved {
        Saved {
            session_id: id.into(),
            cwd: format!("/work/{id}"),
            name: id.into(),
            args: Vec::new(),
            label: None,
            place: 0,
        }
    }

    #[test]
    fn sessions_that_end_while_the_computer_runs_are_not_lost() {
        let mut record = Record::default();
        record.update("boot-1", vec![saved("a"), saved("b")]);
        record.update("boot-1", vec![saved("a")]);
        assert_eq!(record.open, [saved("a")]);
        assert!(record.lost.is_empty());
    }

    #[test]
    fn what_was_open_at_a_restart_is_lost_until_it_runs_again() {
        let mut record = Record::default();
        record.update("boot-1", vec![saved("a"), saved("b"), saved("c")]);
        // After the restart one of them was already started again.
        record.update("boot-2", vec![saved("b")]);
        assert_eq!(record.lost, [saved("a"), saved("c")]);
        assert_eq!(record.open, [saved("b")]);
        // Looking again changes nothing; a session that comes back is no longer lost.
        record.update("boot-2", vec![saved("b")]);
        assert_eq!(record.lost, [saved("a"), saved("c")]);
        record.update("boot-2", vec![saved("b"), saved("c")]);
        assert_eq!(record.lost, [saved("a")]);
        // A second restart keeps what is still lost, once.
        record.update("boot-3", Vec::new());
        assert_eq!(record.lost, [saved("a"), saved("b"), saved("c")]);
        record.update("boot-4", Vec::new());
        assert_eq!(record.lost.len(), 3);
    }

    #[test]
    fn a_missing_boot_id_loses_nothing() {
        let mut record = Record::default();
        record.update("boot-1", vec![saved("a")]);
        record.update("", vec![saved("a")]);
        assert_eq!(record.boot, "boot-1");
        assert!(record.lost.is_empty());
    }
}
