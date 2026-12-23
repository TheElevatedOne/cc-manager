//! The systemd user service that starts the manager session with the user's session
//! (at boot when lingering is on) and brings it back when it ends.
//!
//! The service is `cc-manager manager run`: it starts the manager session in the tmux
//! server of the manager and stays for as long as that session is there. Stopping the
//! service closes the manager session and nothing else: the tmux server and the other
//! sessions are no part of what systemd stops (`KillMode=process`).

use crate::config::Config;
use anyhow::{Context, Result, bail};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// `cc-manager.service`; a manager on another tmux socket has a service of its own.
pub fn unit_name(cfg: &Config) -> String {
    match cfg.socket_name.as_str() {
        "cc-manager" => "cc-manager.service".into(),
        other => format!("cc-manager-{other}.service"),
    }
}

pub fn unit_file(cfg: &Config) -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| crate::config::expand("~/.config"))
        .join("systemd/user")
        .join(unit_name(cfg))
}

/// A word of a unit file's command line.
fn word(text: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@=,".contains(c);
    if !text.is_empty() && text.chars().all(plain) {
        return text.to_string();
    }
    let escaped = text
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%")
        .replace('$', "$$");
    format!("\"{escaped}\"")
}

/// The unit file. `env` is what the session gets of the environment it is installed
/// from: a service starts with next to nothing, and the sessions the manager starts
/// have what it has.
pub fn unit_text(cfg: &Config, exe: &Path, env: &[(String, String)]) -> String {
    let mut program = word(&exe.to_string_lossy());
    if let Some(file) = &cfg.file {
        program = format!("{program} --config {}", word(&file.to_string_lossy()));
    }
    let environment: String = env
        .iter()
        .map(|(key, value)| format!("Environment={}\n", word(&format!("{key}={value}"))))
        .collect();
    format!(
        "# Written by `cc-manager manager service on`; `cc-manager manager service off` removes it.\n\
         [Unit]\n\
         Description=CC Manager: the manager session (Claude Code)\n\
         Documentation=https://github.com/TheElevatedOne/cc-manager\n\
         \n\
         [Service]\n\
         {environment}\
         ExecStart={program} manager run\n\
         ExecStop={program} manager stop\n\
         # The tmux server and the other sessions are not the service's to stop.\n\
         KillMode=process\n\
         Restart=on-failure\n\
         RestartSec=15\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n"
    )
}

/// What the service gets of this environment.
pub fn environment() -> Vec<(String, String)> {
    [
        "PATH",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TMUX_TMPDIR",
        "CLAUDE_CONFIG_DIR",
        // Where the manager keeps what it knows, when that is not the usual place.
        "XDG_STATE_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_CONFIG_HOME",
    ]
    .into_iter()
    .filter_map(|key| Some((key.to_string(), std::env::var(key).ok()?)))
    .filter(|(_, value)| !value.is_empty())
    .collect()
}

fn systemctl(args: &[&str]) -> Result<String> {
    let out = Command::new("systemctl")
        .arg("--user")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .context("systemctl could not be run: is this a systemd system?")?;
    if !out.status.success() {
        bail!(
            "systemctl --user {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// How the service is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub installed: bool,
    /// Started with the user's session.
    pub enabled: bool,
    pub active: bool,
    /// Whether the user's services start at boot, before anybody logs in.
    pub lingering: bool,
}

pub fn status(cfg: &Config) -> Status {
    let unit = unit_name(cfg);
    let is = |what: &str| {
        Command::new("systemctl")
            .args(["--user", what, "--quiet", &unit])
            .stdin(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let user = std::env::var("USER").unwrap_or_default();
    let lingering = Command::new("loginctl")
        .args(["show-user", &user, "--property=Linger", "--value"])
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "yes");
    Status {
        installed: unit_file(cfg).exists(),
        enabled: is("is-enabled"),
        active: is("is-active"),
        lingering,
    }
}

/// Write the service, have it start with the user's session, and start it now.
pub fn install(cfg: &Config, exe: &Path) -> Result<()> {
    let file = unit_file(cfg);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&file, unit_text(cfg, exe, &environment()))?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", &unit_name(cfg)])?;
    // A service that runs has the old command: start it again with the new one.
    systemctl(&["restart", &unit_name(cfg)])?;
    Ok(())
}

/// Stop the service, which closes the manager session, and take it away.
pub fn remove(cfg: &Config) -> Result<()> {
    let file = unit_file(cfg);
    if !file.exists() {
        return Ok(());
    }
    let unit = unit_name(cfg);
    systemctl(&["disable", "--now", &unit])?;
    std::fs::remove_file(&file)?;
    systemctl(&["daemon-reload"])?;
    let _ = systemctl(&["reset-failed", &unit]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_unit_runs_the_manager_and_stops_only_it() {
        let mut cfg = Config::default();
        let env = vec![("PATH".to_string(), "/home/me/bin dir:/usr/bin".to_string())];
        let text = unit_text(&cfg, Path::new("/usr/bin/cc-manager"), &env);
        assert!(text.contains("ExecStart=/usr/bin/cc-manager manager run\n"));
        assert!(text.contains("ExecStop=/usr/bin/cc-manager manager stop\n"));
        assert!(text.contains("KillMode=process\n"));
        assert!(text.contains("Environment=\"PATH=/home/me/bin dir:/usr/bin\"\n"));
        assert!(text.contains("WantedBy=default.target\n"));
        assert_eq!(unit_name(&cfg), "cc-manager.service");
        // Another configuration is another manager with another service.
        cfg.socket_name = "work".into();
        cfg.file = Some(PathBuf::from("/home/me/my config.toml"));
        let text = unit_text(&cfg, Path::new("/opt/100%/cc-manager"), &[]);
        assert!(text.contains(
            "ExecStart=\"/opt/100%%/cc-manager\" --config \"/home/me/my config.toml\" manager run\n"
        ));
        assert_eq!(unit_name(&cfg), "cc-manager-work.service");
    }
}
