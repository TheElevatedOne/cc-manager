//! tmux hosts the sessions: it keeps them running when the dashboard closes and
//! draws them at full fidelity when one is entered.

use crate::config::Config;
use anyhow::{Result, bail};
use std::{
    ffi::OsStr,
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
    /// Open the next session that waits for the user.
    Attention,
    /// Give the session a name: the one on screen, or the n-th of the bar.
    Rename(Option<usize>),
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
    /// The process of the tmux server: another one after a crash or a restart.
    pub server: u32,
}

// A pane whose program has exited has no current path: the directory of its session stands in.
const PANE_FORMAT: &str = "#{session_name}\t#{pane_id}\t#{pane_pid}\t#{session_created}\t#{session_attached}\t#{pane_dead}\t#{pane_dead_status}\t#{@cc-shell}\t#{pid}\t#{?pane_current_path,#{pane_current_path},#{session_path}}";

/// Where [`Tmux::attach_command`] keeps its terminal overrides for the moment of
/// the attach: an entry of its own, so that nothing of the user's is touched.
const OVERRIDE: &str = "terminal-overrides[790]";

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
                tmp.join(format!("tmux-{}", crate::sys::uid())).join(name)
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

    /// Whether the server hosts a session.
    pub fn running(&self) -> bool {
        self.socket_path().exists() && !self.session_names().is_empty()
    }

    /// The process of the server and every pane it has, dead ones too. None when no
    /// server answers, which is something else than a server without panes.
    pub fn roll_call(&self) -> Option<(u32, Vec<String>)> {
        if !self.socket_path().exists() {
            return None;
        }
        // One call, so that both are of the same moment. `list-panes -a` would fail on
        // a server without sessions.
        let out = self
            .run([
                "display-message",
                "-p",
                "#{pid}",
                ";",
                "list-sessions",
                "-F",
                "#{W:#{P:#{pane_id} }}",
            ])
            .ok()?;
        let (server, panes) = out.split_once('\n')?;
        Some((
            server.trim().parse().ok()?,
            panes.split_whitespace().map(str::to_string).collect(),
        ))
    }

    /// Lets the server end when it hosts nothing. tmux itself decides, so a session
    /// that starts at this moment keeps it.
    pub fn end_when_empty(&self) {
        if self.socket_path().exists() {
            let _ = self.run(["if-shell", "-F", "#{S:x}", "", "set -s exit-empty on"]);
        }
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
                let mut f = line.splitn(10, '\t');
                Some(Pane {
                    session: f.next()?.to_string(),
                    pane: f.next()?.to_string(),
                    pid: f.next()?.parse().unwrap_or(0),
                    created: f.next()?.parse().unwrap_or(0),
                    attached: f.next()? != "0",
                    dead: f.next()? == "1",
                    exit: f.next()?.parse().ok(),
                    shell: !matches!(f.next()?, "" | "0"),
                    server: f.next()?.parse().unwrap_or(0),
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
        // The bar is the output of a command, which tmux keeps for every client on
        // its own: a client that has just attached has none yet. Until it has, the
        // bar is what the manager put into `@cc-bar` when it opened the session, so
        // the tabs are there in the first frame. In a condition `,` and `}` end a part.
        let job = format!(
            "#({} status-line --socket '#{{socket_path}}' --current '#{{session_name}}' --width '#{{client_width}}' --drag '#{{@cc-drag}}' --drop '#{{@cc-drop}}')",
            exe.replace('#', "##").replace(',', "#,").replace('}', "#}")
        );
        let left = format!("#{{?#{{!=:{job},}},{job},#{{@cc-bar}}}}");
        let accent = cfg.tmux_accent();
        // The line under the bar: the windows of the session (Claude Code and its
        // shells) when there are shells, then the keys, on a rule.
        let line = "─".repeat(600);
        let label = |keys: &str| key_label(first_key(keys)).to_lowercase();
        // No commas in these texts: they sit inside tmux conditionals.
        let name = "#{?#{@cc-shell},#{window_name},claude}";
        let windows = format!(
            "#{{W:#[range=window|#{{window_index}}] {name} #[norange]·,#[range=window|#{{window_index}}]#[nodim bold] {name} #[default dim]#[norange]·}}"
        );
        let in_claude = format!(
            "{back} dashboard · {shell} shell · {prev}/{next} sessions · {left}/{right_short} move tab · {rename} rename · {attention} needs you",
            back = label(key),
            shell = label(&cfg.shell_key),
            prev = label(&cfg.prev_key),
            next = label(&cfg.next_key),
            left = label(&cfg.move_left_key),
            // `shift+f3/f4` reads better than the modifier twice.
            right_short = {
                let (left, right) = (label(&cfg.move_left_key), label(&cfg.move_right_key));
                match (left.rsplit_once('+'), right.rsplit_once('+')) {
                    (Some((a, _)), Some((b, key))) if a == b => key.to_string(),
                    _ => right,
                }
            },
            rename = label(&cfg.rename_key),
            attention = label(&cfg.attention_key),
        );
        let in_shell = format!(
            "{shell} back to claude · {new} new shell · {next} next shell · exit closes this one",
            shell = label(&cfg.shell_key),
            new = label(&cfg.shell_new_key),
            next = label(&cfg.shell_next_key),
        );
        let rule = format!(
            "──#{{?#{{>:#{{session_windows}},1}},{windows},}} #{{?#{{@cc-shell}},{in_shell},{in_claude}}} {line}"
        );
        // One `bind -n` line for each key of a setting.
        let bind = |keys: &str, command: &str| -> String {
            keys.split_whitespace()
                .map(|key| format!("bind -n {key} {command}\n"))
                .collect()
        };
        let new_shell =
            "new-window -c \"#{session_path}\" ; set -w @cc-shell 1 ; set -w remain-on-exit off";
        let mut keys = String::new();
        keys.push_str("# Back to the dashboard.\n");
        keys.push_str(&bind(key, "detach-client"));
        keys.push_str(
            "# Next and previous session. The manager does the switch, so it also works\n# between sessions of different tmux servers.\n",
        );
        keys.push_str(&bind(
            &cfg.next_key,
            "set -s @cc-manager-request next \\; detach-client",
        ));
        keys.push_str(&bind(
            &cfg.prev_key,
            "set -s @cc-manager-request prev \\; detach-client",
        ));
        keys.push_str("# The next session that waits for an answer.\n");
        keys.push_str(&bind(
            &cfg.attention_key,
            "set -s @cc-manager-request attention \\; detach-client",
        ));
        keys.push_str("# A name for the tab: the manager asks for it and comes back.\n");
        keys.push_str(&bind(
            &cfg.rename_key,
            "set -s @cc-manager-request rename \\; detach-client",
        ));
        keys.push_str("# Move the tab of this session.\n");
        for (setting, to) in [(&cfg.move_left_key, "left"), (&cfg.move_right_key, "right")] {
            keys.push_str(&bind(
                setting,
                &format!(
                    "run-shell {} \\; refresh-client -S",
                    quote(&format!(
                        "{exe} move --socket '#{{socket_path}}' '#{{session_name}}' {to}"
                    ))
                ),
            ));
        }
        keys.push_str(
            "# Shells beside the session, in its directory. They stay until `exit`.\n# From the session to the shell used last and back:\n",
        );
        keys.push_str(&bind(
            &cfg.shell_key,
            &format!(
                "if -F \"#{{@cc-shell}}\" {{ select-window -t \"{{start}}\" }} {{ if -F \"#{{==:#{{session_windows}},1}}\" {{ {new_shell} }} {{ if -F \"#{{W:#{{?window_last_flag,1,}}}}\" {{ last-window }} {{ next-window }} }} }}"
            ),
        ));
        keys.push_str("# One more shell:\n");
        // At the top level of the file a bare `;` would end the binding.
        keys.push_str(&bind(
            &cfg.shell_new_key,
            &new_shell.replace(" ; ", " \\; "),
        ));
        keys.push_str("# The next shell, past the session itself:\n");
        keys.push_str(&bind(
            &cfg.shell_next_key,
            &format!(
                "if -F \"#{{==:#{{session_windows}},1}}\" {{ {new_shell} }} {{ next-window ; if -F \"#{{@cc-shell}}\" {{ }} {{ next-window }} }}"
            ),
        ));
        let drag = quote(&format!(
            "{exe} move --bar '#{{@cc-drag}}' '#{{mouse_status_range}}'"
        ));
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
# The screen of a program that fails stays, so its error can be read.
set -g remain-on-exit failed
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
# The bar: the tabs, fitted to the width, and the usage at the right end.
# Its parts are mouse ranges: dashboard, and the number of each session.
set -g status-format[0] {bar}
# A click on the name returns to the dashboard, a click on a session opens it, a
# click on a window of the line below goes to it. A tab dropped on another tab
# takes its place. A right click asks for the name of a tab.
bind -n MouseDown1Status set -sF @cc-drag \"#{{mouse_status_range}}\"
# While a tab is dragged, the bar marks it and the tab whose place it would take.
bind -n MouseDrag1Status if -F \"#{{!=:#{{mouse_status_range}},#{{@cc-drop}}}}\" {{ set -sF @cc-drop \"#{{mouse_status_range}}\" ; refresh-client -S }}
bind -n MouseUp1Status set -su @cc-drag \\; set -su @cc-drop \\; if -F \"#{{==:#{{mouse_status_range}},window}}\" {{ select-window -t = }} {{ if -F \"#{{==:#{{mouse_status_range}},dashboard}}\" {{ detach-client }} {{ if -F \"#{{mouse_status_range}}\" {{ set -sF @cc-manager-request \"open:#{{mouse_status_range}}\" ; detach-client }} }} }}
bind -n MouseDragEnd1Status if -F \"#{{&&:#{{m/r:^[0-9]+$,#{{mouse_status_range}}}},#{{m/r:^[0-9]+$,#{{@cc-drag}}}}}}\" {{ run-shell {drag} }} \\; set -su @cc-drag \\; set -su @cc-drop \\; refresh-client -S
bind -n MouseDown3Status if -F \"#{{m/r:^[0-9]+$,#{{mouse_status_range}}}}\" {{ set -sF @cc-manager-request \"rename:#{{mouse_status_range}}\" ; detach-client }}
unbind -n WheelUpStatus
unbind -n WheelDownStatus
{ctrl_enter}set -g message-style \"fg={accent},bg=default\"
set -g mode-style reverse
{keys}# The same after the prefix (Ctrl+B, release, then the key), with or without Ctrl held.
bind n set -s @cc-manager-request next \\; detach-client
bind C-n set -s @cc-manager-request next \\; detach-client
bind p set -s @cc-manager-request prev \\; detach-client
bind C-p set -s @cc-manager-request prev \\; detach-client
# Quit CC Manager from inside a session; the sessions keep running.
bind Q set -s @cc-manager-request quit \\; detach-client
# No key of its own scrolls: Claude Code draws on the alternate screen, which has no
# scrollback in tmux, and scrolls itself with the mouse wheel. The keys an earlier
# version bound are taken out of a server that is still running.
unbind -q -n S-PPage
unbind -q -T copy-mode S-PPage
unbind -q -T copy-mode S-NPage
# What an attach sets for its client, should one have died half way.
set -su {override}
source-file -q {user_quoted}
",
            override = OVERRIDE,
            user = user.display(),
            mouse = on_off(cfg.mouse),
            status = if cfg.status_bar { "2" } else { "off" },
            // The command fits the tabs to the width and puts the usage at the right end.
            bar = quote(&format!("#[align=left]{left}")),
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
        let Some(conf) = &self.conf else {
            return Ok(());
        };
        self.configure_with(conf)?;
        // The server outlives its last session for a moment: that the session is gone
        // from a server that is still there says that it was ended, not lost. Not in the
        // file, which other tmux servers get too: a service may wait for theirs to end.
        self.run(["set", "-s", "exit-empty", "off"]).map(|_| ())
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
            "attention" => Request::Attention,
            "rename" => Request::Rename(None),
            other => match other
                .split_once(':')
                .map(|(what, n)| (what, n.parse().ok()))
            {
                Some(("open", Some(n))) => Request::Open(n),
                Some(("rename", Some(n))) => Request::Rename(Some(n)),
                _ => return Request::None,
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

    /// Take back what [`Tmux::attach_command`] sets for its client, after a client
    /// that did not get as far as doing it itself.
    pub fn clear_override(&self) {
        let _ = self.run(["set", "-su", OVERRIDE]);
    }

    /// Command that attaches the current terminal to a session, showing `hint`
    /// for a few seconds once it is on screen.
    ///
    /// The client draws over what is on screen and leaves its last frame there: it
    /// does not switch to the alternate screen and back, does not clear, and prints
    /// nothing when it goes. Going from the dashboard to a session, and from one
    /// session to the next, is then one frame replacing another, with nothing in
    /// between. The terminal has to be on the alternate screen already.
    ///
    /// `bar` is the bar of the session as it is now, for the first frame.
    pub fn attach_command(&self, session: &str, hint: Option<&str>, bar: Option<&str>) -> Command {
        let mut cmd = self.command();
        let target = format!("={session}");
        // A frame is put on screen in one piece.
        cmd.args(["-T", "sync"]);
        if let Some(bar) = bar {
            cmd.args(["set", "-t", &format!("{target}:"), "@cc-bar", bar, ";"]);
        }
        // tmux reads the capabilities of a terminal when a client attaches: set for
        // the moment of the attach, this goes for this client only.
        cmd.args(["set", "-s", OVERRIDE, "*:smcup@:rmcup@:clear=\\E[H", ";"]);
        cmd.args(["attach-session", "-t", &target, ";"]);
        cmd.args(["set", "-su", OVERRIDE]);
        // "[detached]" and "[exited]" are all the client ever writes there.
        cmd.stdout(Stdio::null());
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

/// The first of the keys a setting holds.
pub fn first_key(keys: &str) -> &str {
    keys.split_whitespace().next().unwrap_or("")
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
        // A server that was configured by an older version still has its scroll key.
        tmux.run(["bind", "-n", "S-PPage", "copy-mode", "-eu"])
            .unwrap();
        tmux.configure(&cfg, exe).unwrap();
        tmux.configure(&cfg, exe).unwrap();
        let show = |args: &[&str]| tmux.run(args).unwrap().trim().to_string();
        assert!(!show(&["list-keys"]).contains("S-PPage"));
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
            "C-Enter",
            "MouseDown1Status",
            "MouseUp1Status",
            "MouseDragEnd1Status",
            "MouseDown3Status",
            "S-F2",
            "C-F2",
            "S-F3",
            "S-F4",
            "C-PPage",
            "C-NPage",
            "F6",
            "F7",
        ] {
            assert!(
                keys.lines()
                    .any(|l| l.contains("-T root") && l.contains(key)),
                "{key} is not bound"
            );
        }
        assert_eq!(tmux.panes().len(), 2);
        // Loading the configuration marks no window as a shell.
        assert!(tmux.panes().iter().all(|p| !p.shell));
        assert_eq!(tmux.take_request(), Request::None);
        tmux.run(["set", "-s", "@cc-manager-request", "next"])
            .unwrap();
        assert_eq!(tmux.take_request(), Request::Next);
        assert_eq!(tmux.take_request(), Request::None);
        tmux.run(["set", "-s", "@cc-manager-request", "open:3"])
            .unwrap();
        assert_eq!(tmux.take_request(), Request::Open(3));
        for (text, request) in [
            ("attention", Request::Attention),
            ("rename", Request::Rename(None)),
            ("rename:2", Request::Rename(Some(2))),
        ] {
            tmux.run(["set", "-s", "@cc-manager-request", text])
                .unwrap();
            assert_eq!(tmux.take_request(), request);
        }
        // The bar is what its command printed, and until a new client has that,
        // what the manager set for the first frame.
        let bar = show(&["show", "-gv", "status-format[0]"]);
        assert!(bar.contains("status-line") && bar.contains("#{@cc-bar}"));
        // An attach sets the bar of the session and, for the moment of the attach,
        // what keeps the client from switching screens. Here it fails for want of a
        // terminal, which is the one case that leaves the latter behind.
        let overrides = || show(&["show", "-s", "terminal-overrides"]);
        let before = overrides();
        let mut attach = tmux.attach_command(&name, None, Some("#[fg=red]tabs, and usage"));
        let status = attach
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success());
        assert_eq!(
            show(&["show", "-t", &format!("={name}:"), "-v", "@cc-bar"]),
            "#[fg=red]tabs, and usage"
        );
        assert!(overrides().contains("smcup@"));
        tmux.clear_override();
        assert_eq!(overrides(), before);
        // Taking it back twice is not an error.
        tmux.clear_override();
        assert_eq!(overrides(), before);

        tmux.reset_to_defaults().unwrap();
        assert_eq!(show(&["show", "-gv", "status"]), "on");
        assert!(!show(&["list-keys"]).contains("F2"));
        assert!(show(&["list-keys", "-T", "prefix"]).contains("detach-client"));
        tmux.configure(&cfg, exe).unwrap();
        assert_eq!(show(&["show", "-gv", "status"]), "2");

        tmux.kill_session(&name).unwrap();
        assert_eq!(tmux.session_names(), ["a-b-c-2"]);

        // The shell key opens a shell beside the session and comes back from it;
        // the shell stays open.
        let windows = || {
            show(&[
                "list-windows",
                "-t",
                "=a-b-c-2:",
                "-F",
                "#{window_active}#{@cc-shell}",
            ])
        };
        let press = |key: &str| {
            let command = keys
                .lines()
                .filter_map(|l| l.split_once("-T root"))
                .filter_map(|(_, rest)| rest.trim_start().split_once(char::is_whitespace))
                .find(|(bound, _)| *bound == key)
                .map(|(_, command)| command.trim())
                .unwrap_or_else(|| panic!("{key} is not bound"));
            // The command of the binding, run in the session as the key would. In
            // a command given as one text the separator is a bare `;`.
            let command = command.replace("\\;", ";");
            tmux.run(["if", "-t", "=a-b-c-2:", "-F", "1", &command])
                .unwrap();
        };
        press("F2");
        assert_eq!(windows(), "0\n11");
        press("F2");
        assert_eq!(windows(), "1\n01");
        press("F2");
        assert_eq!(windows(), "0\n11");
        press("S-F2");
        assert_eq!(windows(), "0\n01\n11");
        press("C-F2");
        assert_eq!(windows(), "0\n11\n01");
        let panes = tmux.panes();
        assert_eq!(panes.len(), 3);
        assert_eq!(
            panes
                .iter()
                .filter(|p| p.shell && p.session == "a-b-c-2")
                .count(),
            2
        );
        assert_eq!(tmux.capture_many(&["%1", "%2"]).len(), 2);
        tmux.run(["kill-server"]).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
