//! Every key of the manager in one place. The dashboard reads its keys from
//! here, and its help and `cc-manager keys` (and from it the README) show these
//! lists, so they cannot tell different stories.

use crate::{config::Config, tmux::key_label};
use anyhow::{Result, bail};

/// What a key of the dashboard does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Act {
    Open,
    Up,
    Down,
    First,
    Last,
    MoveUp,
    MoveDown,
    New,
    Close,
    Name,
    Shell,
    Send,
    Mark,
    NeedsYou,
    Answer,
    Decline,
    Filter,
    Mute,
    Defaults,
    OpenManager,
    SetupManager,
    MakeManager,
    TakeOver,
    Restore,
    Forget,
    Preview,
    Usage,
    Refresh,
    Help,
    Quit,
}

/// An action of the dashboard: its name in `[keys]` of the configuration, the
/// keys it has unless the configuration says otherwise, and what it does.
pub struct Binding {
    pub act: Act,
    pub name: &'static str,
    pub keys: &'static str,
    pub what: &'static str,
}

const fn bind(act: Act, name: &'static str, keys: &'static str, what: &'static str) -> Binding {
    Binding {
        act,
        name,
        keys,
        what,
    }
}

/// The actions of the dashboard. Keys are written as the dashboard reads them:
/// a character (`x`, `J`, `/`), or `enter`, `space`, `tab`, `up`, `down`, `left`,
/// `right`, `home`, `end`, `pgup`, `pgdn`, `del`, `ins`, `backspace`, `f1`...`f12`,
/// with `ctrl+`, `alt+`, `shift+` before it. Several keys are separated by spaces.
pub const DASHBOARD: &[Binding] = &[
    bind(Act::Open, "open", "enter l right", "open the session"),
    bind(Act::Up, "up", "up k", "select the session above"),
    bind(Act::Down, "down", "down j", "select the session below"),
    bind(Act::First, "first", "home", "select the first session"),
    bind(Act::Last, "last", "end", "select the last session"),
    bind(Act::MoveUp, "move_up", "shift+up K", "move the tab up"),
    bind(
        Act::MoveDown,
        "move_down",
        "shift+down J",
        "move the tab down",
    ),
    bind(Act::New, "new", "n", "start a session"),
    bind(
        Act::Close,
        "close",
        "x del",
        "close the session; its conversation is kept",
    ),
    bind(Act::Name, "name", "r", "name the tab"),
    bind(Act::Shell, "shell", "s", "open the session in its shell"),
    bind(
        Act::Send,
        "send",
        "i",
        "send a prompt, to the marked sessions if any",
    ),
    bind(
        Act::Mark,
        "mark",
        "space",
        "mark the session; esc takes the marks off",
    ),
    bind(
        Act::NeedsYou,
        "needs_you",
        "a",
        "go to the next session that needs you",
    ),
    bind(
        Act::Answer,
        "answer",
        "y",
        "answer the question of the session",
    ),
    bind(
        Act::Decline,
        "decline",
        "d",
        "decline its question (esc in the session)",
    ),
    bind(
        Act::Filter,
        "filter",
        "/",
        "filter the list; esc shows all again",
    ),
    bind(
        Act::Mute,
        "mute",
        "M",
        "notifications of the session off and on",
    ),
    bind(
        Act::Defaults,
        "defaults",
        "D",
        "the model and effort new sessions get",
    ),
    bind(
        Act::OpenManager,
        "open_manager",
        "g",
        "open the manager session, starting it if needed; creates it when there is none",
    ),
    bind(
        Act::SetupManager,
        "setup_manager",
        "G",
        "create the manager session, or change its name, mode, Remote Control and service",
    ),
    bind(
        Act::MakeManager,
        "make_manager",
        "m",
        "make the session the manager, or stop it being one",
    ),
    bind(
        Act::TakeOver,
        "take_over",
        "t",
        "take over a session from another terminal",
    ),
    bind(
        Act::Restore,
        "restore",
        "b",
        "bring back the sessions from before a restart",
    ),
    bind(
        Act::Forget,
        "forget",
        "B",
        "forget the sessions from before a restart",
    ),
    bind(Act::Preview, "preview", "p", "show or hide the preview"),
    bind(Act::Usage, "usage", "u", "read the usage limits now"),
    bind(Act::Refresh, "refresh", "R f5", "refresh the list"),
    bind(Act::Help, "help", "? f1", "these keys"),
    bind(Act::Quit, "quit", "q", "quit; the sessions keep running"),
];

const NAMED: [&str; 14] = [
    "enter",
    "space",
    "tab",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "pgup",
    "pgdn",
    "del",
    "ins",
    "backspace",
];

/// Whether `key` is written the way the dashboard reads keys.
fn well_formed(key: &str) -> bool {
    let mut rest = key;
    for prefix in ["ctrl+", "alt+", "shift+"] {
        rest = rest.strip_prefix(prefix).unwrap_or(rest);
    }
    let function = rest
        .strip_prefix('f')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| (1..=12).contains(&n));
    // Digits open the session with that number and Esc leaves things.
    rest.chars().count() == 1 && !rest.chars().all(|c| c.is_ascii_digit())
        || NAMED.contains(&rest)
        || function
}

/// The keys of an action: the ones from `[keys]`, else the built-in ones.
fn keys_of<'a>(cfg: &'a Config, binding: &'a Binding) -> &'a str {
    cfg.keys
        .get(binding.name)
        .map(String::as_str)
        .unwrap_or(binding.keys)
}

/// Every key of the dashboard with its action. Fails on a `[keys]` entry that
/// names no action, on a key that cannot be read and on a key given twice.
pub fn keymap(cfg: &Config) -> Result<Vec<(String, Act)>> {
    for name in cfg.keys.keys() {
        if !DASHBOARD.iter().any(|b| b.name == name) {
            let names: Vec<&str> = DASHBOARD.iter().map(|b| b.name).collect();
            bail!(
                "[keys]: there is no action '{name}'. The actions are: {}",
                names.join(", ")
            );
        }
    }
    let mut map: Vec<(String, Act)> = Vec::new();
    for binding in DASHBOARD {
        for key in keys_of(cfg, binding).split_whitespace() {
            if !well_formed(key) {
                bail!(
                    "[keys] {}: '{key}' is not a key the dashboard can read",
                    binding.name
                );
            }
            if let Some((_, other)) = map.iter().find(|(k, _)| k == key) {
                let other = DASHBOARD
                    .iter()
                    .find(|b| b.act == *other)
                    .map_or("", |b| b.name);
                bail!(
                    "[keys]: '{key}' is given to both {other} and {}",
                    binding.name
                );
            }
            map.push((key.to_string(), binding.act));
        }
    }
    Ok(map)
}

pub struct Entry {
    pub keys: String,
    pub what: String,
}

fn entry(keys: impl Into<String>, what: impl Into<String>) -> Entry {
    Entry {
        keys: keys.into(),
        what: what.into(),
    }
}

/// The keys of the dashboard for showing: pairs that belong together share a line.
pub fn dashboard(cfg: &Config) -> Vec<Entry> {
    let pairs: [(Act, Act, &str); 5] = [
        (Act::Up, Act::Down, "select the session above, below"),
        (Act::First, Act::Last, "select the first, the last session"),
        (Act::MoveUp, Act::MoveDown, "move the tab up, down"),
        (
            Act::Answer,
            Act::Decline,
            "answer the question of the session, decline it",
        ),
        (
            Act::Restore,
            Act::Forget,
            "bring back the sessions from before a restart, forget them",
        ),
    ];
    let show = |act: Act| {
        let binding = DASHBOARD.iter().find(|b| b.act == act);
        binding
            .map(|b| {
                keys_of(cfg, b)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default()
            .replace("up", "↑")
            .replace("down", "↓")
            .replace("right", "→")
            .replace("left", "←")
    };
    let mut out = Vec::new();
    for binding in DASHBOARD {
        if pairs.iter().any(|(_, second, _)| *second == binding.act) {
            continue;
        }
        // An action whose keys were all taken away is left out.
        match pairs.iter().find(|(first, _, _)| *first == binding.act) {
            Some((first, second, what)) => {
                let (one, other) = (show(*first), show(*second));
                if !one.is_empty() || !other.is_empty() {
                    out.push(entry(format!("{one} / {other}"), *what));
                }
            }
            None => {
                let keys = show(binding.act);
                if !keys.is_empty() {
                    out.push(entry(keys, binding.what));
                }
            }
        }
        if binding.act == Act::Open {
            out.push(entry("1-9", "open the session with that number"));
        }
    }
    out
}

/// All the keys a tmux setting holds, spelled out: `F3 C-PPage` → `f3, ctrl+pgup`.
pub fn spell(setting: &str) -> String {
    setting
        .split_whitespace()
        .map(|key| {
            key_label(key)
                .to_lowercase()
                .replace("ppage", "pgup")
                .replace("npage", "pgdn")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The keys inside a session.
pub fn session(cfg: &Config) -> Vec<Entry> {
    let mut list = vec![
        entry(spell(&cfg.detach_key), "back to the dashboard"),
        entry(spell(&cfg.prev_key), "the previous session"),
        entry(spell(&cfg.next_key), "the next session"),
        entry(spell(&cfg.attention_key), "the next session that needs you"),
        entry(spell(&cfg.move_left_key), "move the tab to the left"),
        entry(spell(&cfg.move_right_key), "move the tab to the right"),
        entry(spell(&cfg.rename_key), "name the tab"),
        entry(
            spell(&cfg.shell_key),
            "to the shell of the session and back",
        ),
        entry(spell(&cfg.shell_new_key), "one more shell"),
        entry(spell(&cfg.shell_next_key), "the next shell"),
    ];
    if cfg.ctrl_enter_newline {
        list.push(entry("ctrl+enter", "a new line in the prompt"));
    }
    list.push(entry(
        "ctrl+b Q",
        "quit CC Manager; the sessions keep running",
    ));
    if cfg.mouse {
        list.push(entry(
            "click",
            "a tab opens it; CC Manager is the dashboard",
        ));
        list.push(entry("drag", "a tab onto another moves it there"));
        list.push(entry("right click", "name the tab"));
    }
    list.retain(|e| !e.keys.is_empty());
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_spelled_out() {
        assert_eq!(spell("F3 C-PPage"), "f3, ctrl+pgup");
        assert_eq!(spell("C-q"), "ctrl+q");
        assert_eq!(spell(""), "");
        assert!(
            session(&Config::default())
                .iter()
                .any(|e| e.keys == "shift+f2")
        );
    }

    #[test]
    fn the_built_in_keys_are_sound() {
        let cfg = Config::default();
        let map = keymap(&cfg).unwrap();
        assert!(map.contains(&("x".to_string(), Act::Close)));
        assert!(map.contains(&("shift+up".to_string(), Act::MoveUp)));
        // Every action has a key and a line in the help.
        for binding in DASHBOARD {
            assert!(
                map.iter().any(|(_, act)| *act == binding.act),
                "{}",
                binding.name
            );
        }
        let help = dashboard(&cfg);
        assert!(help.iter().any(|e| e.keys == "↑, k / ↓, j"));
        assert!(help.iter().any(|e| e.keys == "b / B"));
        // A key that is a slash is not mistaken for the separator of a pair.
        assert!(help.iter().any(|e| e.keys == "/"));
        // Each action is on one line: alone, or as one half of a pair.
        assert_eq!(help.len(), DASHBOARD.len() - 5 + 1);
    }

    #[test]
    fn keys_can_be_changed_and_mistakes_are_named() {
        let mut cfg = Config::default();
        cfg.keys.insert("close".into(), "ctrl+w".into());
        let map = keymap(&cfg).unwrap();
        assert!(map.contains(&("ctrl+w".to_string(), Act::Close)));
        assert!(!map.iter().any(|(key, _)| key == "x"));
        assert!(dashboard(&cfg).iter().any(|e| e.keys == "ctrl+w"));
        cfg.keys.insert("quit".into(), "ctrl+w".into());
        assert!(keymap(&cfg).unwrap_err().to_string().contains("both"));
        cfg.keys.insert("quit".into(), "banana".into());
        assert!(keymap(&cfg).unwrap_err().to_string().contains("banana"));
        cfg.keys.clear();
        cfg.keys.insert("explode".into(), "e".into());
        assert!(keymap(&cfg).unwrap_err().to_string().contains("no action"));
        cfg.keys.clear();
        cfg.keys.insert("open".into(), "1".into());
        assert!(keymap(&cfg).is_err());
    }
}
