//! tmux hosts the sessions: it keeps them running when the dashboard closes and
//! draws them at full fidelity when one is entered.

use crate::config::Config;
use anyhow::{Result, bail};
use std::{
    ffi::OsStr,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Socket {
    /// `tmux -L <name>`
    Name(String),
    /// `tmux -S <path>`
    Path(PathBuf),
}

/// A wish the user expressed with a key inside a session, carried out by the manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    None,
    /// Quit the manager; the sessions keep running.
    Quit,
    /// Open the next session.
    Next,
    /// Open the previous session.
    Previous,
    /// Open the n-th session of the bar (clicked with the mouse).
    Open(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tmux {
    pub socket: Socket,
    /// Configuration file the server is started with; only for the managed server.
    pub conf: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Pane {
    pub session: String,
    pub pane: String,
    pub pid: u32,
    pub cwd: String,
    pub created: i64,
    pub attached: bool,
    /// The program in the pane has exited with an error; its last output is still shown.
    pub dead: bool,
    /// The exit status of that program.
    pub exit: Option<i32>,
    /// A shell opened beside the session, not the session itself.
    pub shell: bool,
}

const PANE_FORMAT: &str = "#{session_name}\t#{pane_id}\t#{pane_pid}\t#{session_created}\t#{session_attached}\t#{pane_dead}\t#{pane_dead_status}\t#{@cc-shell}\t#{pane_current_path}";

impl Tmux {
    /// The server that hosts the sessions started by the manager.
    pub fn managed(cfg: &Config) -> Tmux {
        let conf = crate::config::state_dir().join(format!("tmux-{}.conf", cfg.socket_name));
        Tmux {
            socket: Socket::Name(cfg.socket_name.clone()),
            conf: Some(conf),
        }
    }

    pub fn at(path: &Path) -> Tmux {
        Tmux {
            socket: Socket::Path(path.to_path_buf()),
            conf: None,
        }
    }

    pub fn socket_path(&self) -> PathBuf {
        match &self.socket {
            Socket::Path(path) => path.clone(),
            Socket::Name(name) => {
                let tmp = std::env::var_os("TMUX_TMPDIR")
                    .filter(|d| !d.is_empty())
                    .map(PathBuf::from)
                    .unwrap_or_else(|| PathBuf::from("/tmp"));
                let uid = std::fs::metadata("/proc/self")
                    .map(|m| m.uid())
                    .unwrap_or(0);
                tmp.join(format!("tmux-{uid}")).join(name)
            }
        }
    }

    pub fn command(&self) -> Command {
        let mut cmd = Command::new("tmux");
        if let Some(conf) = self.conf.as_ref().filter(|c| c.exists()) {
            cmd.arg("-f").arg(conf);
        }
        match &self.socket {
            Socket::Name(name) => cmd.arg("-L").arg(name),
            Socket::Path(path) => cmd.arg("-S").arg(path),
        };
        cmd.env_remove("TMUX").env_remove("TMUX_PANE");
        // Started from inside a Claude Code session (the manager session uses the CLI):
        // its private variables must not leak into the sessions started here.
        if std::env::var_os("CLAUDECODE").is_some() {
            for (key, _) in std::env::vars_os() {
                let name = key.to_string_lossy();
                if name.starts_with("CLAUDE_CODE_")
                    || matches!(name.as_ref(), "CLAUDECODE" | "CLAUDE_PID" | "CLAUDE_EFFORT")
                {
                    cmd.env_remove(&key);
                }
            }
        }
        cmd
    }

    pub fn run<I, S>(&self, args: I) -> Result<String>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let out = self.command().args(args).stdin(Stdio::null()).output()?;
        if !out.status.success() {
            bail!("tmux: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    pub fn running(&self) -> bool {
        self.socket_path().exists() && self.run(["list-sessions", "-F", "#{session_name}"]).is_ok()
    }

    pub fn panes(&self) -> Vec<Pane> {
        if !self.socket_path().exists() {
            return Vec::new();
        }
        let Ok(out) = self.run(["list-panes", "-a", "-F", PANE_FORMAT]) else {
            return Vec::new();
        };
        out.lines()
            .filter_map(|line| {
                let mut f = line.splitn(9, '\t');
                Some(Pane {
                    session: f.next()?.to_string(),
                    pane: f.next()?.to_string(),
                    pid: f.next()?.parse().unwrap_or(0),
                    created: f.next()?.parse().unwrap_or(0),
                    attached: f.next()? != "0",
                    dead: f.next()? == "1",
                    exit: f.next()?.parse().ok(),
                    shell: !matches!(f.next()?, "" | "0"),
                    cwd: f.next().unwrap_or("").to_string(),
                })
            })
            .collect()
    }

    /// A session name tmux accepts and that is not taken yet.
    pub fn free_name(&self, wanted: &str) -> String {
        let clean: String = wanted
            .trim()
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '-' | '_' | '+') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let clean = clean.trim_matches('-');
        let base = if clean.is_empty() { "session" } else { clean };
        let taken: Vec<String> = self.panes().into_iter().map(|p| p.session).collect();
        let mut name = base.to_string();
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{base}-{n}");
            n += 1;
        }
        name
    }

    /// Start a detached session running `argv` in `cwd`. Returns its name.
    pub fn new_session(
        &self,
        name: &str,
        cwd: &Path,
        argv: &[String],
        env: &[(String, String)],
        size: Option<(u16, u16)>,
    ) -> Result<String> {
        let name = self.free_name(name);
        let mut args: Vec<String> = ["new-session", "-d", "-s", &name, "-c"]
            .map(String::from)
            .to_vec();
        args.push(cwd.to_string_lossy().into_owned());
        if let Some((w, h)) = size {
            args.extend(["-x".into(), w.to_string(), "-y".into(), h.to_string()]);
        }
        for (key, value) in env {
            args.extend(["-e".into(), format!("{key}={value}")]);
        }
        args.push("--".into());
        args.extend(argv.iter().cloned());
        self.run(&args)?;
        // Keep the screen of a program that fails, so its error can be read. A program
        // that fails at once is gone before this, which is an error of its own.
        let target = format!("={name}:");
        if self
            .run([
                "set-option",
                "-w",
                "-t",
                &target,
                "remain-on-exit",
                "failed",
            ])
            .is_err()
        {
            bail!("`{}` ended at once", argv.join(" "));
        }
        Ok(name)
    }

    /// Write the tmux configuration of the managed server. The server reads it when it
    /// starts (`-f`), so the user's own `tmux.conf` is not loaded into it.
    pub fn write_conf(&self, cfg: &Config, exe: &Path) -> Result<()> {
        let Some(conf) = &self.conf else {
            return Ok(());
        };
        let mut exe = shell_quote(&exe.to_string_lossy());
        if let Some(file) = &cfg.file {
            exe = format!("{exe} --config {}", shell_quote(&file.to_string_lossy()));
        }
        let on_off = |b: bool| if b { "on" } else { "off" };
        let quote = |s: &str| {
            format!(
                "\"{}\"",
                s.replace('\\', "\\\\")
                    .replace('"', "\\\"")
                    .replace('$', "\\$")
            )
        };
        let key = cfg.detach_key.as_str();
        let left = format!(
            "#({exe} status-line --socket '#{{socket_path}}' --current '#{{session_name}}')"
        );
        let right = format!("#({exe} usage --tmux) ");
        let accent = cfg.tmux_accent();
        // The line under the bar: a rule that carries the keys.
        let line = "─".repeat(600);
        let shell_key = cfg.shell_key.as_str();
        let shell_label = key_label(shell_key).to_lowercase();
        // No commas in these texts: they sit inside a tmux conditional.
        let rule = format!(
            "#{{?#{{@cc-shell}},── shell in #{{session_path}} · {shell_label} or exit to close it and return to the session {line},── {back} dashboard · {shell_label} shell · {prev} previous session · {next} next session · shift+pgup scroll {line}}}",
            back = key_label(key).to_lowercase(),
            prev = key_label(&cfg.prev_key).to_lowercase(),
            next = key_label(&cfg.next_key).to_lowercase(),
        );
        let user = crate::config::expand(&cfg.tmux_conf);
        let text = format!(
            "# Written by cc-manager every time it starts; changes here are lost.
# Your own settings go in {user}, which is loaded at the end.
set -s escape-time 0
set -s extended-keys on
set -s focus-events on
set -s set-clipboard on
set -g default-terminal tmux-256color
set -g allow-passthrough on
set -g history-limit 50000
# Size of a session nobody has opened yet.
set -g default-size 200x50
set -g mouse {mouse}
set -g set-titles on
set -g set-titles-string \"CC Manager - #S\"
set -g status {status}
set -g status-format[1] \"#[dim]{rule}\"
set -g status-position top
set -g status-interval 2
set -g status-style bg=default,fg=default
set -g status-left-length 300
set -g status-right-length 100
# The bar. Its parts are mouse ranges: dashboard, and the number of each session.
set -g status-format[0] {bar}
# A click on the name returns to the dashboard, a click on a session opens it.
bind -n MouseDown1Status if -F \"#{{==:#{{mouse_status_range}},dashboard}}\" {{ detach-client }} {{ if -F \"#{{mouse_status_range}}\" {{ set -sF @cc-manager-request \"open:#{{mouse_status_range}}\" ; detach-client }} }}
unbind -n WheelUpStatus
unbind -n WheelDownStatus
{ctrl_enter}set -g message-style \"fg={accent},bg=default\"
set -g mode-style reverse
# Back to the dashboard.
bind -n {key} detach-client
# Next and previous session. The manager does the switch, so it also works
# between sessions of different tmux servers.
bind -n {next_key} set -s @cc-manager-request next \\; detach-client
bind -n {prev_key} set -s @cc-manager-request prev \\; detach-client
# The same after the prefix (Ctrl+B, release, then the key), with or without Ctrl held.
bind n set -s @cc-manager-request next \\; detach-client
bind C-n set -s @cc-manager-request next \\; detach-client
bind p set -s @cc-manager-request prev \\; detach-client
bind C-p set -s @cc-manager-request prev \\; detach-client
# Quit CC Manager from inside a session; the sessions keep running.
bind Q set -s @cc-manager-request quit \\; detach-client
# Scroll back without the prefix; the mouse wheel works too.
bind -n S-PPage copy-mode -eu
bind -T copy-mode S-PPage send-keys -X page-up
bind -T copy-mode S-NPage send-keys -X page-down
# A shell in the directory of the session; the same key closes it again.
bind -n {shell_key} if -F \"#{{@cc-shell}}\" {{ kill-window }} {{ new-window -c \"#{{session_path}}\" ; set -w @cc-shell 1 }}
source-file -q {user_quoted}
",
            user = user.display(),
            next_key = cfg.next_key,
            prev_key = cfg.prev_key,
            mouse = on_off(cfg.mouse),
            status = if cfg.status_bar { "2" } else { "off" },
            bar = quote(&format!("#[align=left]{left}#[align=right]{right}")),
            ctrl_enter = if cfg.ctrl_enter_newline {
                // Claude Code submits on Ctrl+Enter when it runs in tmux; Alt+Enter is its newline.
                "bind -n C-Enter if -F \"#{@cc-shell}\" { send-keys C-Enter } { send-keys M-Enter }\n"
            } else {
                ""
            },
            user_quoted = quote(&user.to_string_lossy()),
        );
        if let Some(dir) = conf.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(conf, text)?;
        Ok(())
    }

    /// Apply the configuration to the running server. Safe to repeat.
    pub fn configure(&self, cfg: &Config, exe: &Path) -> Result<()> {
        self.write_conf(cfg, exe)?;
        match &self.conf {
            Some(conf) => self.configure_with(conf),
            None => Ok(()),
        }
    }

    /// Load a configuration file written by [`Tmux::write_conf`] into this server.
    pub fn configure_with(&self, conf: &Path) -> Result<()> {
        self.run(["source-file".as_ref(), conf.as_os_str()])?;
        // Appending is not idempotent, so remember that it was done.
        let configured = self.run(["show", "-sv", "@cc-manager"]).unwrap_or_default();
        if configured.trim() != "1" {
            self.run([
                "set",
                "-as",
                "terminal-features",
                ",*:RGB:hyperlinks:extkeys:usstyle",
                ";",
                "set",
                "-s",
                "@cc-manager",
                "1",
            ])?;
        }
        Ok(())
    }

    pub fn session_names(&self) -> Vec<String> {
        let out = self
            .run(["list-sessions", "-F", "#{session_name}"])
            .unwrap_or_default();
        out.lines().map(str::to_string).collect()
    }

    /// Undo whatever configuration the server was started with: every global option,
    /// hook and key binding goes back to the tmux default. Running programs are untouched.
    pub fn reset_to_defaults(&self) -> Result<()> {
        let mut script = String::new();
        for flags in ["-s", "-g", "-gw"] {
            let mut seen: Vec<String> = Vec::new();
            for line in self.run(["show-options", flags])?.lines() {
                let name = line.split([' ', '[']).next().unwrap_or("").to_string();
                if !name.is_empty() && !seen.contains(&name) {
                    script.push_str(&format!("set-option {flags}u {name}\n"));
                    seen.push(name);
                }
            }
        }
        let mut seen: Vec<String> = Vec::new();
        for line in self.run(["show-hooks", "-g"]).unwrap_or_default().lines() {
            let name = line.split([' ', '[']).next().unwrap_or("").to_string();
            if !name.is_empty() && !seen.contains(&name) {
                script.push_str(&format!("set-hook -gu {name}\n"));
                seen.push(name);
            }
        }
        // The default key bindings, as a server without any configuration lists them.
        let pristine = Command::new("tmux")
            .args([
                "-L",
                "cc-manager-defaults",
                "-f",
                "/dev/null",
                "start-server",
                ";",
                "list-keys",
            ])
            .env_remove("TMUX")
            .stdin(Stdio::null())
            .output()?;
        let keys = String::from_utf8_lossy(&pristine.stdout);
        if pristine.status.success() && keys.lines().count() > 50 {
            for table in ["prefix", "root", "copy-mode", "copy-mode-vi"] {
                script.push_str(&format!("unbind-key -a -T {table}\n"));
            }
            script.push_str(&keys);
        }
        let file =
            std::env::temp_dir().join(format!("cc-manager-reset-{}.conf", std::process::id()));
        std::fs::write(&file, script)?;
        // Single lines may fail (an option that cannot be unset); the rest still applies.
        let _ = self.run(["source-file".as_ref(), file.as_os_str()]);
        let _ = std::fs::remove_file(&file);
        Ok(())
    }

    /// What the user asked for with a key inside a session. Clears the request.
    pub fn take_request(&self) -> Request {
        let value = self
            .run(["show", "-sv", "@cc-manager-request"])
            .unwrap_or_default();
        let request = match value.trim() {
            "quit" => Request::Quit,
            "next" => Request::Next,
            "prev" => Request::Previous,
            other => match other.strip_prefix("open:").and_then(|n| n.parse().ok()) {
                Some(n) => Request::Open(n),
                None => return Request::None,
            },
        };
        let _ = self.run(["set", "-su", "@cc-manager-request"]);
        request
    }

    pub fn kill_session(&self, session: &str) -> Result<()> {
        self.run(["kill-session", "-t", &format!("={session}")])
            .map(|_| ())
    }

    /// The visible screen of a pane, with colours when `ansi`. With `history` the
    /// 200 lines above it too: when a program fails, tmux scrolls its output up there.
    pub fn capture(&self, pane: &str, ansi: bool, history: bool) -> Result<String> {
        let mut args = vec!["capture-pane", "-p", "-t", pane];
        if ansi {
            args.push("-e");
        }
        if !history {
            return self.run(args);
        }
        args.extend(["-S", "-200"]);
        // The output and the note that the program ended are a screen apart.
        let text = self.run(args)?;
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        Ok(lines.join("\n"))
    }

    /// The visible screen of several panes with one call to tmux. A pane that is
    /// gone gives an empty screen.
    pub fn capture_many(&self, panes: &[&str]) -> Vec<String> {
        const MARK: &str = "\u{1e}cc-manager-next\u{1e}";
        if panes.is_empty() {
            return Vec::new();
        }
        let mut args: Vec<&str> = Vec::new();
        for pane in panes {
            // `if-shell -F` keeps the list going when a pane has just closed.
            args.extend(["capture-pane", "-p", "-t", pane, ";"]);
            args.extend(["display-message", "-p", MARK, ";"]);
        }
        args.pop();
        match self.run(args) {
            Ok(out) => {
                let mut screens: Vec<String> = out
                    .split(MARK)
                    .take(panes.len())
                    .map(|s| s.trim_matches('\n').to_string())
                    .collect();
                screens.resize(panes.len(), String::new());
                screens
            }
            // One pane failed the whole list: ask for each on its own.
            Err(_) => panes
                .iter()
                .map(|pane| self.capture(pane, false, false).unwrap_or_default())
                .collect(),
        }
    }

    /// Type `text` into a pane and, when `enter`, submit it.
    pub fn send_text(&self, pane: &str, text: &str, enter: bool) -> Result<()> {
        self.run(["send-keys", "-t", pane, "-l", "--", text])?;
        if enter {
            // Claude Code takes text followed at once by Enter for a paste.
            std::thread::sleep(std::time::Duration::from_millis(200));
            self.run(["send-keys", "-t", pane, "Enter"])?;
        }
        Ok(())
    }

    /// Command that attaches the current terminal to a session, showing `hint`
    /// for a few seconds once it is on screen.
    pub fn attach_command(&self, session: &str, hint: Option<&str>) -> Command {
        let mut cmd = self.command();
        cmd.args(["attach-session", "-t", &format!("={session}")]);
        if let Some(hint) = hint {
            cmd.args([
                ";",
                "display-message",
                "-d",
                "6000",
                &hint.replace('#', "##"),
            ]);
        }
        cmd
    }
}

/// `C-q` → `Ctrl+Q`, `M-x` → `Alt+X`.
pub fn key_label(key: &str) -> String {
    let (prefix, rest) = match key.split_once('-') {
        Some(("C", rest)) => ("Ctrl+", rest),
        Some(("M", rest)) => ("Alt+", rest),
        Some(("S", rest)) => ("Shift+", rest),
        _ => ("", key),
    };
    let rest = if rest.chars().count() == 1 {
        rest.to_uppercase()
    } else {
        rest.to_string()
    };
    format!("{prefix}{rest}")
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_spelled_out() {
        assert_eq!(key_label("C-q"), "Ctrl+Q");
        assert_eq!(key_label("M-x"), "Alt+X");
        assert_eq!(key_label("F2"), "F2");
        assert_eq!(key_label("C-PPage"), "Ctrl+PPage");
    }

    /// The generated configuration must be accepted by a real tmux, the bindings must
    /// exist, and resetting a server to the defaults must not break it.
    #[test]
    fn tmux_accepts_the_configuration() {
        if Command::new("tmux").arg("-V").output().is_err() {
            eprintln!("tmux is not installed: skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("ccm-tmux-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tmux = Tmux {
            socket: Socket::Path(dir.join("socket")),
            conf: Some(dir.join("tmux.conf")),
        };
        let cfg = Config {
            tmux_conf: dir.join("user.conf").to_string_lossy().into_owned(),
            ..Config::default()
        };
        std::fs::write(dir.join("user.conf"), "set -g @from-user yes\n").unwrap();
        let exe = Path::new("/usr/bin/true");
        tmux.write_conf(&cfg, exe).unwrap();
        let argv = ["sleep".to_string(), "60".to_string()];
        let name = tmux
            .new_session("a.b c", &dir, &argv, &[], Some((100, 30)))
            .unwrap();
        assert_eq!(name, "a-b-c");
        assert_eq!(
            tmux.new_session("a.b c", &dir, &argv, &[], None).unwrap(),
            "a-b-c-2"
        );
        tmux.configure(&cfg, exe).unwrap();
        tmux.configure(&cfg, exe).unwrap();
        let show = |args: &[&str]| tmux.run(args).unwrap().trim().to_string();
        assert_eq!(show(&["show", "-gv", "status"]), "2");
        assert_eq!(show(&["show", "-gv", "@from-user"]), "yes");
        assert_eq!(
            show(&["show", "-sv", "terminal-features"])
                .matches("hyperlinks")
                .count(),
            1
        );
        let keys = show(&["list-keys"]);
        for key in [
            "C-q",
            "F2",
            "F3",
            "F4",
            "S-PPage",
            "C-Enter",
            "MouseDown1Status",
        ] {
            assert!(
                keys.lines()
                    .any(|l| l.contains("-T root") && l.contains(key)),
                "{key} is not bound"
            );
        }
        assert_eq!(tmux.panes().len(), 2);
        assert_eq!(tmux.take_request(), Request::None);
        tmux.run(["set", "-s", "@cc-manager-request", "next"])
            .unwrap();
        assert_eq!(tmux.take_request(), Request::Next);
        assert_eq!(tmux.take_request(), Request::None);
        tmux.run(["set", "-s", "@cc-manager-request", "open:3"])
            .unwrap();
        assert_eq!(tmux.take_request(), Request::Open(3));
        assert!(show(&["show", "-gv", "status-format[0]"]).contains("status-line"));

        tmux.reset_to_defaults().unwrap();
        assert_eq!(show(&["show", "-gv", "status"]), "on");
        assert!(!show(&["list-keys"]).contains("F2"));
        assert!(show(&["list-keys", "-T", "prefix"]).contains("detach-client"));
        tmux.configure(&cfg, exe).unwrap();
        assert_eq!(show(&["show", "-gv", "status"]), "2");

        tmux.kill_session(&name).unwrap();
        assert_eq!(tmux.session_names(), ["a-b-c-2"]);
        tmux.run(["kill-server"]).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
