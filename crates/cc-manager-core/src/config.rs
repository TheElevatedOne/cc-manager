//! Configuration file (`~/.config/cc-manager/config.toml`) and persistent state.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Program started for a new session.
    pub claude_bin: String,
    /// Arguments added to every session started by the manager.
    pub default_args: Vec<String>,
    /// Globs of project directories offered in the new-session dialog, e.g. `~/workdir/*/*`.
    pub project_roots: Vec<String>,
    /// Show only the sessions in these directories and below them. Empty: all.
    /// For a second manager that looks after one group of projects only.
    pub only_dirs: Vec<String>,
    /// Models offered in the new-session dialog.
    pub models: Vec<String>,
    /// Model and effort every session gets that names none at its start. Empty:
    /// what Claude Code itself would take. The dashboard (`D`) and
    /// `cc-manager defaults` can set other values, which then win over these.
    pub default_model: String,
    pub default_effort: String,
    /// Name of the tmux server socket that hosts managed sessions.
    pub socket_name: String,
    /// Key (tmux notation) that returns from a session to the dashboard.
    pub detach_key: String,
    /// Key that goes from the session to its shell and back. The first press opens
    /// a shell in the directory of the session; it stays open until `exit`.
    pub shell_key: String,
    /// Key that opens one more shell, and key that goes to the next shell.
    pub shell_new_key: String,
    pub shell_next_key: String,
    /// Keys that open the previous and the next session from inside a session.
    /// Every key setting can hold several keys, separated by spaces.
    pub prev_key: String,
    pub next_key: String,
    /// Keys that move the tab of the session to the left and to the right.
    pub move_left_key: String,
    pub move_right_key: String,
    /// Key that asks for a new name of the tab.
    pub rename_key: String,
    /// Key that opens the next session that waits for the user.
    pub attention_key: String,
    /// Ctrl+Enter inside a session starts a new line instead of sending the prompt.
    pub ctrl_enter_newline: bool,
    /// In kitty, read its keyboard protocol, so that Shift+Enter and Ctrl+Enter are not a plain Enter.
    pub kitty_keys: bool,
    /// Also bind the detach key in tmux servers the manager did not start.
    pub bind_foreign_detach: bool,
    /// Replace the configuration of other tmux servers that host only Claude Code
    /// sessions with the built-in one, when a session there is opened.
    pub restyle_foreign: bool,
    /// tmux configuration loaded after the built-in one, for your own settings.
    pub tmux_conf: String,
    /// Show the keys for a few seconds when a session is opened.
    pub show_keys: bool,
    /// Accent colour as `#rrggbb`; the default is Claude Code's own.
    pub accent: String,
    /// Show the bar with session tabs and usage while inside a session.
    pub status_bar: bool,
    /// tmux mouse support inside sessions.
    pub mouse: bool,
    /// Dashboard refresh interval in milliseconds.
    pub refresh_ms: u64,
    /// Ask the OAuth usage endpoint when nothing newer than this many seconds is known.
    pub usage_refresh_secs: u64,
    /// Read usage limits from the account's OAuth usage endpoint.
    pub oauth_usage: bool,
    /// The names in the manager are the names of the sessions: every session starts
    /// under its name (the one given, else the one its conversation had, else its
    /// directory's), and a tab named in the manager is renamed in Claude Code.
    pub real_names: bool,
    pub manager: ManagerConfig,
    pub notify: NotifyConfig,
    /// Keys of the dashboard, by action: `close = "x del"`. `cc-manager keys`
    /// lists the actions and the keys they have.
    pub keys: BTreeMap<String, String>,
    /// Keep a small background process that watches the sessions: it sends the
    /// notifications and notes which sessions are open, for after a restart.
    pub watcher: bool,
    /// The file this was read from, when given explicitly.
    #[serde(skip)]
    pub file: Option<PathBuf>,
}

/// When and how the user is told about a session.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NotifyConfig {
    pub enabled: bool,
    /// Show desktop notifications (with `notify-send`).
    pub desktop: bool,
    /// A session waits for an answer: a permission, a question, a plan.
    pub needs_you: bool,
    /// A session has finished a turn that ran at least `min_work_secs`.
    pub finished: bool,
    pub min_work_secs: u64,
    /// The program of a session exited with an error.
    pub failed: bool,
    /// A session is gone while it worked or waited.
    pub ended: bool,
    /// Nothing for the session that is on screen in the terminal in use.
    pub quiet_when_viewing: bool,
    /// A shell command run for every notification, with `CCM_EVENT`
    /// (`needs-you`, `finished`, `failed`, `ended`), `CCM_SESSION`, `CCM_DIR`,
    /// `CCM_DETAIL` and `CCM_TEXT` in its environment.
    pub command: String,
}

impl Default for NotifyConfig {
    fn default() -> Self {
        NotifyConfig {
            enabled: true,
            desktop: true,
            needs_you: true,
            finished: true,
            min_work_secs: 20,
            failed: true,
            ended: true,
            quiet_when_viewing: true,
            command: String::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ManagerConfig {
    /// Directory of the manager session; a session running there is the manager.
    pub cwd: Option<String>,
    /// Command that starts the manager session. Empty: `claude --continue` in `cwd`.
    pub command: Vec<String>,
    /// Extra environment for the manager session.
    pub env: BTreeMap<String, String>,
    /// Give the manager session the right to run `cc-manager` and tell it how, through
    /// `.claude/settings.local.json` in its directory.
    pub grant: bool,
    /// Refuse the manager's attempts to start a session in a terminal or a tmux of its own.
    pub strict: bool,
    /// Name of the manager session: of its tab, of the session in Claude Code and in
    /// Remote Control. Empty: the name of its directory for the tab, Claude Code's own.
    pub name: Option<String>,
    /// The permission mode it starts in: `bypass`, `auto`, `accept-edits`, `plan` or
    /// `manual`. Empty: the one Claude Code is set to.
    pub permission_mode: Option<String>,
    /// Start it with Remote Control on, so that it can be reached from the Claude apps.
    pub remote_control: bool,
    /// Put the `cc-sessions` skill into its directory, unless you have a skill of that
    /// name yourself.
    pub skill: bool,
}

impl Default for ManagerConfig {
    fn default() -> Self {
        Self {
            cwd: None,
            command: Vec::new(),
            env: BTreeMap::new(),
            grant: true,
            strict: true,
            name: None,
            permission_mode: None,
            remote_control: true,
            skill: true,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            claude_bin: "claude".into(),
            default_args: Vec::new(),
            project_roots: Vec::new(),
            models: ["fable", "opus", "sonnet", "haiku"]
                .map(String::from)
                .to_vec(),
            only_dirs: Vec::new(),
            default_model: String::new(),
            default_effort: String::new(),
            socket_name: "cc-manager".into(),
            detach_key: "C-q".into(),
            shell_key: "F2".into(),
            shell_new_key: "S-F2".into(),
            shell_next_key: "C-F2".into(),
            prev_key: "F3 C-PPage".into(),
            next_key: "F4 C-NPage".into(),
            move_left_key: "S-F3".into(),
            move_right_key: "S-F4".into(),
            rename_key: "F6".into(),
            attention_key: "F7".into(),
            ctrl_enter_newline: true,
            kitty_keys: true,
            bind_foreign_detach: true,
            restyle_foreign: true,
            tmux_conf: "~/.config/cc-manager/tmux.conf".into(),
            show_keys: true,
            accent: "#d77757".into(),
            status_bar: true,
            mouse: true,
            refresh_ms: 1000,
            usage_refresh_secs: 300,
            oauth_usage: true,
            real_names: true,
            manager: ManagerConfig::default(),
            notify: NotifyConfig::default(),
            keys: BTreeMap::new(),
            watcher: true,
            file: None,
        }
    }
}

impl Config {
    /// The accent colour in tmux notation.
    pub fn tmux_accent(&self) -> String {
        let hex = self.accent.trim_start_matches('#');
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            format!("#{hex}")
        } else {
            "red".into()
        }
    }

    /// Read the given file, which must exist, or else the default file, which need not.
    pub fn load(file: Option<&std::path::Path>) -> Result<Config> {
        let path = file.map(PathBuf::from).unwrap_or_else(config_path);
        match fs::read_to_string(&path) {
            Ok(text) => {
                let mut cfg: Config =
                    toml::from_str(&text).with_context(|| format!("{}", path.display()))?;
                cfg.file = file.map(|f| f.canonicalize().unwrap_or(f.to_path_buf()));
                Ok(cfg)
            }
            Err(e) if file.is_some() => Err(e).with_context(|| format!("{}", path.display())),
            Err(_) => Ok(Config::default()),
        }
    }
}

/// Expand a leading `~` to the home directory.
pub fn expand(path: &str) -> PathBuf {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
    if path == "~" {
        home
    } else if let Some(rest) = path.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(path)
    }
}

/// Replace the home directory prefix with `~` for display.
pub fn tilde(path: &str) -> String {
    if let Some(home) = dirs::home_dir() {
        let home = home.to_string_lossy();
        if path == home {
            return "~".into();
        }
        if let Some(rest) = path.strip_prefix(&format!("{home}/")) {
            return format!("~/{rest}");
        }
    }
    path.to_string()
}

/// A directory of the XDG layout: what the variable names, else the usual place under the
/// home directory. The same on every system, macOS too, as terminal programs there do.
fn xdg(variable: &str, usual: &str) -> PathBuf {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| expand(usual))
}

/// `~/.config`
pub fn config_home() -> PathBuf {
    xdg("XDG_CONFIG_HOME", "~/.config")
}

/// `~/.local/share`
pub fn data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", "~/.local/share")
}

/// `~/.cache`
pub fn cache_home() -> PathBuf {
    xdg("XDG_CACHE_HOME", "~/.cache")
}

pub fn config_path() -> PathBuf {
    config_home().join("cc-manager/config.toml")
}

pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", "~/.local/state").join("cc-manager")
}

pub fn cache_dir() -> PathBuf {
    cache_home().join("cc-manager")
}

/// The manager session: where it runs and how it is started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagerSetup {
    pub dir: PathBuf,
    pub name: Option<String>,
    /// `None`: the mode Claude Code is set to.
    pub mode: Option<crate::status::Mode>,
    pub remote_control: bool,
}

/// What the manager remembers between runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub manager_session_id: Option<String>,
    pub manager_cwd: Option<String>,
    /// How the manager session starts, as set up in the manager: its name, its
    /// permission mode (an empty text is Claude Code's own) and Remote Control.
    /// Nothing here means the configuration file.
    #[serde(default)]
    pub manager_name: Option<String>,
    #[serde(default)]
    pub manager_mode: Option<String>,
    #[serde(default)]
    pub manager_remote: Option<bool>,
    /// The keys of the sessions in the order the user gave them. Sessions that are
    /// not in it follow, oldest first.
    #[serde(default)]
    pub order: Vec<String>,
    /// Names the user gave in the manager, by session key. They win over the name
    /// Claude Code has for the session.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// Names given in the manager that Claude Code has not been told yet, by
    /// session key: its session was busy or had something typed.
    #[serde(default)]
    pub pending_names: BTreeMap<String, String>,
    /// Sessions that send no notifications.
    #[serde(default)]
    pub muted: BTreeSet<String>,
    /// Model and effort for new sessions as set in the manager. An empty text
    /// means Claude Code's own choice; nothing here means the configuration file.
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
}

/// Where a session is moved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Left,
    Right,
    First,
    Last,
    /// The n-th place, counted from 1.
    At(usize),
    /// The place of another session, as when a tab is dropped on a tab.
    Onto(String),
}

/// Runs `change` while nobody else, process or thread, holds the lock of this name
/// in the state directory.
pub fn locked<T>(name: &str, change: impl FnOnce() -> Result<T>) -> Result<T> {
    use std::os::fd::AsRawFd;
    let dir = state_dir();
    fs::create_dir_all(&dir)?;
    let lock = fs::File::create(dir.join(name))?;
    // SAFETY: flock on a descriptor this function owns; it is released when the
    // file is closed at the end of the function.
    if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    change()
}

/// Replaces a file in one step: a reader never sees half of it, and after a power cut
/// it holds the old text or the new one. The text has to be on the disk before the
/// name is, else some file systems (XFS) come back with an empty file.
pub fn write_durably(file: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let dir = file.parent().context("a file without a directory")?;
    fs::create_dir_all(dir)?;
    let mut part = file.as_os_str().to_owned();
    part.push(format!(".{}", std::process::id()));
    let mut out = fs::File::create(&part)?;
    out.write_all(text.as_bytes())?;
    out.sync_all()?;
    drop(out);
    fs::rename(&part, file)?;
    // The new name lasts once its directory is written. Not every file system can be
    // told to; the text is safe either way.
    if let Ok(dir) = fs::File::open(dir) {
        let _ = dir.sync_all();
    }
    Ok(())
}

impl State {
    pub fn load() -> State {
        fs::read_to_string(state_dir().join("state.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        write_durably(
            &state_dir().join("state.json"),
            &serde_json::to_string_pretty(self)?,
        )
    }

    /// Change the saved state. The dashboard, the commands and the keys of the bar
    /// all write it, so each change is read, made and written under a lock.
    pub fn update<T>(change: impl FnOnce(&mut State) -> T) -> Result<T> {
        locked("state.lock", || {
            let mut state = State::load();
            let out = change(&mut state);
            state.save()?;
            Ok(out)
        })
    }

    /// The model and the effort a session gets when its start names none.
    /// Passed on the command line, they win over what `/model` in some session
    /// made Claude Code save as its default.
    pub fn defaults(&self, cfg: &Config) -> (Option<String>, Option<String>) {
        let pick = |set: &Option<String>, configured: &str| {
            set.clone()
                .unwrap_or_else(|| configured.to_string())
                .split_whitespace()
                .next()
                .map(str::to_string)
        };
        (
            pick(&self.default_model, &cfg.default_model),
            pick(&self.default_effort, &cfg.default_effort),
        )
    }

    /// Drop everything remembered about a session that is gone.
    pub fn forget(&mut self, key: &str) {
        self.order.retain(|k| k != key);
        self.labels.remove(key);
        self.pending_names.remove(key);
        self.muted.remove(key);
    }

    /// Every session key something is remembered about.
    pub fn known(&self) -> BTreeSet<String> {
        let mut keys: BTreeSet<String> = self.order.iter().cloned().collect();
        keys.extend(self.labels.keys().cloned());
        keys.extend(self.muted.iter().cloned());
        keys
    }

    /// Move a session among the ones shown (`shown` in their order on screen,
    /// without the manager, which stays first). False when nothing moved.
    pub fn place(&mut self, shown: &[String], key: &str, to: &Place) -> bool {
        let mut keys = shown.to_vec();
        let Some(from) = keys.iter().position(|k| k == key) else {
            return false;
        };
        let last = keys.len() - 1;
        let target = match to {
            Place::Left => from.saturating_sub(1),
            Place::Right => (from + 1).min(last),
            Place::First => 0,
            Place::Last => last,
            Place::At(n) => n.saturating_sub(1).min(last),
            Place::Onto(other) => match keys.iter().position(|k| k == other) {
                Some(at) => at,
                None => return false,
            },
        };
        if target == from {
            return false;
        }
        let moved = keys.remove(from);
        keys.insert(target, moved);
        // Keys of sessions that are not on screen right now keep their turn at the end.
        let rest: Vec<String> = self
            .order
            .iter()
            .filter(|k| !keys.contains(k))
            .cloned()
            .collect();
        keys.extend(rest);
        self.order = keys;
        true
    }

    /// Directory of the manager session: chosen in the dashboard, else from the config.
    pub fn manager_dir(&self, cfg: &Config) -> Option<PathBuf> {
        self.manager_cwd
            .as_deref()
            .or(cfg.manager.cwd.as_deref())
            .map(expand)
    }

    /// The manager session as it is set up: what the manager was told, else the
    /// configuration file. `None` when there is no manager.
    pub fn manager(&self, cfg: &Config) -> Option<ManagerSetup> {
        let text = |set: &Option<String>, configured: &Option<String>| {
            set.as_ref()
                .or(configured.as_ref())
                .map(|text| text.trim().to_string())
                .filter(|text| !text.is_empty())
        };
        Some(ManagerSetup {
            dir: self.manager_dir(cfg)?,
            name: text(&self.manager_name, &cfg.manager.name),
            mode: text(&self.manager_mode, &cfg.manager.permission_mode)
                .and_then(|mode| crate::status::Mode::named(&mode)),
            remote_control: self.manager_remote.unwrap_or(cfg.manager.remote_control),
        })
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn tabs_move() {
        let shown = keys(&["a", "b", "c", "d"]);
        let mut state = State::default();
        assert!(state.place(&shown, "c", &Place::Left));
        assert_eq!(state.order, keys(&["a", "c", "b", "d"]));
        let shown = state.order.clone();
        assert!(state.place(&shown, "a", &Place::Last));
        assert_eq!(state.order, keys(&["c", "b", "d", "a"]));
        let shown = state.order.clone();
        assert!(state.place(&shown, "a", &Place::At(2)));
        assert_eq!(state.order, keys(&["c", "a", "b", "d"]));
        let shown = state.order.clone();
        // Dropped on another tab: it takes that tab's place.
        assert!(state.place(&shown, "d", &Place::Onto("a".into())));
        assert_eq!(state.order, keys(&["c", "d", "a", "b"]));
        let shown = state.order.clone();
        // Nothing to do: already first, unknown session, unknown target.
        assert!(!state.place(&shown, "c", &Place::Left));
        assert!(!state.place(&shown, "x", &Place::Right));
        assert!(!state.place(&shown, "c", &Place::Onto("x".into())));
        assert!(state.place(&shown, "c", &Place::At(99)));
        assert_eq!(state.order, keys(&["d", "a", "b", "c"]));
    }

    #[test]
    fn defaults_come_from_the_manager_then_the_file() {
        let cfg = Config {
            default_model: "fable".into(),
            ..Config::default()
        };
        let mut state = State::default();
        assert_eq!(state.defaults(&cfg), (Some("fable".into()), None));
        state.default_model = Some("opus".into());
        state.default_effort = Some("high".into());
        assert_eq!(
            state.defaults(&cfg),
            (Some("opus".into()), Some("high".into()))
        );
        // Set to nothing in the manager: Claude Code decides, whatever the file says.
        state.default_model = Some(String::new());
        assert_eq!(state.defaults(&cfg).0, None);
    }

    #[test]
    fn hidden_tabs_keep_their_turn() {
        let mut state = State {
            order: keys(&["a", "gone", "b"]),
            ..State::default()
        };
        assert!(state.place(&keys(&["a", "b"]), "b", &Place::First));
        assert_eq!(state.order, keys(&["b", "a", "gone"]));
        state.labels.insert("gone".into(), "Old".into());
        state.muted.insert("b".into());
        assert_eq!(state.known().len(), 3);
        state.forget("gone");
        state.forget("b");
        assert_eq!(state.order, keys(&["a"]));
        assert!(state.labels.is_empty() && state.muted.is_empty());
    }
}
