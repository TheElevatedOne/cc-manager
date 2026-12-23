//! The service that starts the manager session with the user's session and brings it
//! back when it ends: a systemd user service on Linux (at boot too when lingering is
//! on), a launchd agent on macOS.
//!
//! The service is `cc-manager manager run`: it starts the manager session in the tmux
//! server of the manager and stays for as long as that session is there. Stopping the
//! service closes the manager session and nothing else: the tmux server and the other
//! sessions are no part of what is stopped (`KillMode=process`, `AbandonProcessGroup`).

use crate::{
    config::{self, Config},
    sys::{self, MAC},
};
use anyhow::{Context, Result, bail};
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

/// What the service is on this system, for messages.
pub fn kind() -> &'static str {
    if MAC {
        "launchd agent"
    } else {
        "systemd user service"
    }
}

/// `cc-manager.service`, on macOS the label of the agent; a manager on another tmux
/// socket has a service of its own.
pub fn unit_name(cfg: &Config) -> String {
    name(cfg, MAC)
}

fn name(cfg: &Config, mac: bool) -> String {
    let other = match cfg.socket_name.as_str() {
        "cc-manager" => None,
        other => Some(other),
    };
    match (mac, other) {
        (false, None) => "cc-manager.service".into(),
        (false, Some(other)) => format!("cc-manager-{other}.service"),
        (true, None) => LABEL.into(),
        (true, Some(other)) => format!("{LABEL}.{other}"),
    }
}

const LABEL: &str = "io.github.theelevatedone.cc-manager";

pub fn unit_file(cfg: &Config) -> PathBuf {
    if MAC {
        let agents = config::expand("~/Library/LaunchAgents");
        agents.join(format!("{}.plist", unit_name(cfg)))
    } else {
        config::config_home()
            .join("systemd/user")
            .join(unit_name(cfg))
    }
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

/// The launchd agent, a property list. What systemd does with `ExecStop` the manager
/// does itself when launchd asks it to end.
pub fn plist_text(cfg: &Config, exe: &Path, env: &[(String, String)]) -> String {
    let xml = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    let mut program = vec![exe.to_string_lossy().into_owned()];
    if let Some(file) = &cfg.file {
        program.extend(["--config".to_string(), file.to_string_lossy().into_owned()]);
    }
    program.extend(["manager".to_string(), "run".to_string()]);
    let program: String = program
        .iter()
        .map(|word| format!("\t\t<string>{}</string>\n", xml(word)))
        .collect();
    let environment: String = env
        .iter()
        .map(|(key, value)| {
            format!(
                "\t\t<key>{}</key>\n\t\t<string>{}</string>\n",
                xml(key),
                xml(value)
            )
        })
        .collect();
    let label = xml(&name(cfg, true));
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <!-- Written by `cc-manager manager service on`; `cc-manager manager service off` removes it. -->\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \t<key>Label</key>\n\
         \t<string>{label}</string>\n\
         \t<key>ProgramArguments</key>\n\
         \t<array>\n\
         {program}\
         \t</array>\n\
         \t<key>EnvironmentVariables</key>\n\
         \t<dict>\n\
         {environment}\
         \t</dict>\n\
         \t<key>RunAtLoad</key>\n\
         \t<true/>\n\
         \t<key>KeepAlive</key>\n\
         \t<dict>\n\
         \t\t<key>SuccessfulExit</key>\n\
         \t\t<false/>\n\
         \t</dict>\n\
         \t<key>ThrottleInterval</key>\n\
         \t<integer>15</integer>\n\
         \t<key>ProcessType</key>\n\
         \t<string>Background</string>\n\
         \t<!-- The tmux server and the other sessions are not the agent's to stop. -->\n\
         \t<key>AbandonProcessGroup</key>\n\
         \t<true/>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// What the service gets of this environment.
pub fn environment() -> Vec<(String, String)> {
    [
        "PATH",
        "HOME",
        "SHELL",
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

fn run(program: &str, args: &[&str]) -> Result<String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("{program} could not be run"))?;
    if !out.status.success() {
        bail!(
            "{program} {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn systemctl(args: &[&str]) -> Result<String> {
    let mut all = vec!["--user"];
    all.extend(args);
    run("systemctl", &all).context(
        "the service needs systemd with a user session (under WSL: `systemd=true` in /etc/wsl.conf)",
    )
}

/// Where launchd keeps the agents of a user: the one of the desktop session, and the
/// one a user has without it (over SSH).
fn domains() -> [String; 2] {
    let uid = sys::uid();
    [format!("gui/{uid}"), format!("user/{uid}")]
}

/// The agent as launchd knows it: `(domain/label, what launchd says about it)`.
fn loaded(cfg: &Config) -> Option<(String, String)> {
    let label = unit_name(cfg);
    domains().into_iter().find_map(|domain| {
        let target = format!("{domain}/{label}");
        let said = run("launchctl", &["print", &target]).ok()?;
        Some((target, said))
    })
}

/// Take the agent out of launchd, which ends it, and wait until it is gone.
fn unload(cfg: &Config) {
    for _ in 0..40 {
        let Some((target, _)) = loaded(cfg) else {
            return;
        };
        let _ = run("launchctl", &["bootout", &target]);
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// How the service is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub installed: bool,
    /// Started with the user's session.
    pub enabled: bool,
    pub active: bool,
    /// Whether the user's services start at boot, before anybody logs in. A launchd
    /// agent never does.
    pub lingering: bool,
    /// Whether this system can have them start at boot at all.
    pub can_linger: bool,
}

pub fn status(cfg: &Config) -> Status {
    let installed = unit_file(cfg).exists();
    if MAC {
        let said = loaded(cfg).map(|(_, said)| said);
        return Status {
            installed,
            enabled: installed,
            active: said.is_some_and(|said| said.contains("state = running")),
            lingering: false,
            can_linger: false,
        };
    }
    let unit = unit_name(cfg);
    let is = |what: &str| {
        Command::new("systemctl")
            .args(["--user", what, "--quiet", &unit])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    };
    let user = std::env::var("USER").unwrap_or_default();
    let lingering = Command::new("loginctl")
        .args(["show-user", &user, "--property=Linger", "--value"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "yes");
    Status {
        installed,
        enabled: is("is-enabled"),
        active: is("is-active"),
        lingering,
        can_linger: true,
    }
}

/// Write the service, have it start with the user's session, and start it now.
pub fn install(cfg: &Config, exe: &Path) -> Result<()> {
    let file = unit_file(cfg);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if MAC {
        // An agent that runs has the old command: it is loaded again with the new one.
        unload(cfg);
        std::fs::write(&file, plist_text(cfg, exe, &environment()))?;
        let file = file.to_string_lossy();
        let mut last = None;
        for domain in domains() {
            match run("launchctl", &["bootstrap", &domain, &file]) {
                Ok(_) => return Ok(()),
                Err(error) => last = Some(error),
            }
        }
        return Err(last.expect("there are two domains"));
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
    if MAC {
        unload(cfg);
        std::fs::remove_file(&file)?;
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
        assert_eq!(name(&cfg, false), "cc-manager.service");
        // Another configuration is another manager with another service.
        cfg.socket_name = "work".into();
        cfg.file = Some(PathBuf::from("/home/me/my config.toml"));
        let text = unit_text(&cfg, Path::new("/opt/100%/cc-manager"), &[]);
        assert!(text.contains(
            "ExecStart=\"/opt/100%%/cc-manager\" --config \"/home/me/my config.toml\" manager run\n"
        ));
        assert_eq!(name(&cfg, false), "cc-manager-work.service");
    }

    #[test]
    fn the_agent_runs_the_manager_and_leaves_tmux_alone() {
        let mut cfg = Config::default();
        let env = vec![("PATH".to_string(), "/opt/a&b/bin:/usr/bin".to_string())];
        let text = plist_text(&cfg, Path::new("/opt/homebrew/bin/cc-manager"), &env);
        assert!(text.contains("<string>io.github.theelevatedone.cc-manager</string>"));
        assert!(text.contains(
            "\t\t<string>/opt/homebrew/bin/cc-manager</string>\n\t\t<string>manager</string>\n\t\t<string>run</string>\n"
        ));
        assert!(text.contains("<key>PATH</key>\n\t\t<string>/opt/a&amp;b/bin:/usr/bin</string>"));
        assert!(text.contains("<key>AbandonProcessGroup</key>\n\t<true/>"));
        assert!(text.contains("<key>SuccessfulExit</key>\n\t\t<false/>"));
        cfg.socket_name = "work".into();
        cfg.file = Some(PathBuf::from("/Users/me/my <config>.toml"));
        let text = plist_text(&cfg, Path::new("/usr/local/bin/cc-manager"), &[]);
        assert!(text.contains("<string>io.github.theelevatedone.cc-manager.work</string>"));
        assert!(text.contains(
            "<string>--config</string>\n\t\t<string>/Users/me/my &lt;config&gt;.toml</string>"
        ));
        // What macOS itself says about the file.
        if MAC {
            let file = std::env::temp_dir().join(format!("ccm-agent-{}.plist", std::process::id()));
            std::fs::write(&file, &text).unwrap();
            let checked = Command::new("plutil")
                .arg("-lint")
                .arg(&file)
                .output()
                .unwrap();
            std::fs::remove_file(&file).unwrap();
            assert!(
                checked.status.success(),
                "{}",
                String::from_utf8_lossy(&checked.stdout)
            );
        }
    }
}
