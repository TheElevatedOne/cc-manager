//! Configuration file (`~/.config/cc-manager/config.toml`) and persistent state.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Program started for a new session.
    pub claude_bin: String,
    /// Arguments added to every session started by the manager.
    pub default_args: Vec<String>,
    /// Globs of project directories offered in the new-session dialog, e.g. `~/workdir/*/*`.
    pub project_roots: Vec<String>,
    /// Models offered in the new-session dialog.
    pub models: Vec<String>,
    /// Name of the tmux server socket that hosts managed sessions.
    pub socket_name: String,
    /// Key (tmux notation) that returns from a session to the dashboard.
    pub detach_key: String,
    /// Key that opens a shell in the directory of the session, and closes it again.
    pub shell_key: String,
    /// Keys that open the previous and the next session from inside a session.
    pub prev_key: String,
    pub next_key: String,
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
    pub manager: ManagerConfig,
    /// The file this was read from, when given explicitly.
    #[serde(skip)]
    pub file: Option<PathBuf>,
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
}

impl Default for ManagerConfig {
    fn default() -> Self {
        Self {
            cwd: None,
            command: Vec::new(),
            env: BTreeMap::new(),
            grant: true,
            strict: true,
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
            socket_name: "cc-manager".into(),
            detach_key: "C-q".into(),
            shell_key: "F2".into(),
            prev_key: "F3".into(),
            next_key: "F4".into(),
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
            manager: ManagerConfig::default(),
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

pub fn config_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| expand("~/.config"))
        .join("cc-manager/config.toml")
}

pub fn state_dir() -> PathBuf {
    dirs::state_dir()
        .unwrap_or_else(|| expand("~/.local/state"))
        .join("cc-manager")
}

pub fn cache_dir() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| expand("~/.cache"))
        .join("cc-manager")
}

/// What the manager remembers between runs.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub manager_session_id: Option<String>,
    pub manager_cwd: Option<String>,
}

impl State {
    pub fn load() -> State {
        fs::read_to_string(state_dir().join("state.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let dir = state_dir();
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("state.json"), serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// Directory of the manager session: chosen in the dashboard, else from the config.
    pub fn manager_dir(&self, cfg: &Config) -> Option<PathBuf> {
        self.manager_cwd
            .as_deref()
            .or(cfg.manager.cwd.as_deref())
            .map(expand)
    }
}
