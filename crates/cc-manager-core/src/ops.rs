//! Actions on sessions, shared by the dashboard and the command line.

use crate::{
    config::{self, Config, State},
    sessions::{Host, Session},
    tmux::Tmux,
};
use anyhow::{Result, bail};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

/// How a new session gets its conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Start {
    #[default]
    New,
    /// The most recent conversation of the directory.
    Continue,
    /// Claude Code's own conversation picker.
    Pick,
    /// A conversation by id.
    Resume(String),
}

#[derive(Debug, Clone, Default)]
pub struct StartOptions {
    pub cwd: PathBuf,
    pub name: Option<String>,
    pub start: Start,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub extra_args: Vec<String>,
    /// Size of the terminal the session will be shown in.
    pub size: Option<(u16, u16)>,
}

fn dir_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "session".into())
}

/// Start a Claude Code session in the manager's tmux server. Returns the tmux session name.
pub fn start(cfg: &Config, exe: &Path, opts: &StartOptions) -> Result<String> {
    if !opts.cwd.is_dir() {
        bail!("{} is not a directory", opts.cwd.display());
    }
    let mut argv = vec![cfg.claude_bin.clone()];
    argv.extend(cfg.default_args.iter().cloned());
    match &opts.start {
        Start::New => {}
        Start::Continue => argv.push("--continue".into()),
        Start::Pick => argv.push("--resume".into()),
        Start::Resume(id) => argv.extend(["--resume".into(), id.clone()]),
    }
    // A start that names no model or effort gets the manager's. On the command
    // line they win over what a switch in some session made Claude Code save.
    let (default_model, default_effort) = State::load().defaults(cfg);
    let named = |flag: &str| {
        let with_value = format!("{flag}=");
        opts.extra_args
            .iter()
            .chain(&cfg.default_args)
            .any(|a| a == flag || a.starts_with(&with_value))
    };
    let or_default = |own: &Option<String>, default: Option<String>, flag: &str| {
        own.clone()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| default.filter(|_| !named(flag)))
    };
    let model = or_default(&opts.model, default_model, "--model");
    let effort = or_default(&opts.effort, default_effort, "--effort");
    for (flag, value) in [
        ("--model", &model),
        ("--effort", &effort),
        ("--name", &opts.name),
    ] {
        if let Some(value) = value.as_ref().filter(|v| !v.trim().is_empty()) {
            argv.extend([flag.to_string(), value.trim().to_string()]);
        }
    }
    argv.extend(opts.extra_args.iter().cloned());
    let label = opts
        .name
        .clone()
        .filter(|n| !n.trim().is_empty())
        .unwrap_or(dir_name(&opts.cwd));
    let tmux = Tmux::managed(cfg);
    tmux.write_conf(cfg, exe)?;
    let name = tmux.new_session(&label, &opts.cwd, &argv, &[], opts.size)?;
    tmux.configure(cfg, exe)?;
    // Nothing of an earlier session that had this name applies to the new one.
    let key = format!("managed:{name}");
    if State::load().known().contains(&key) {
        State::update(|state| state.forget(&key))?;
    }
    crate::notify::ensure_watcher(cfg, exe);
    Ok(name)
}

/// Start the manager session: the configured command, else `claude --continue`
/// (or a new conversation) in the manager directory.
pub fn start_manager(
    cfg: &Config,
    state: &State,
    exe: &Path,
    size: Option<(u16, u16)>,
) -> Result<String> {
    let Some(dir) = state.manager_dir(cfg) else {
        bail!("no manager session chosen: select a session and press m, or set [manager] cwd")
    };
    let mut env: Vec<(String, String)> = cfg
        .manager
        .env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    env.push(("CC_MANAGER_ROLE".into(), "manager".into()));
    crate::role::sync(cfg, exe, state, None)?;
    let tmux = Tmux::managed(cfg);
    tmux.write_conf(cfg, exe)?;
    let name = if cfg.manager.command.is_empty() {
        let mut argv = vec![cfg.claude_bin.clone()];
        argv.extend(cfg.default_args.iter().cloned());
        if crate::projects::last_conversation(&dir).is_some() {
            argv.push("--continue".into());
        }
        // The manager's own model and effort, as for every session.
        let (model, effort) = state.defaults(cfg);
        for (flag, value) in [("--model", model), ("--effort", effort)] {
            if let Some(value) = value.filter(|_| !cfg.default_args.iter().any(|a| a == flag)) {
                argv.extend([flag.to_string(), value]);
            }
        }
        tmux.new_session(&dir_name(&dir), &dir, &argv, &env, size)?
    } else {
        let mut argv = cfg.manager.command.clone();
        argv[0] = config::expand(&argv[0]).to_string_lossy().into_owned();
        tmux.new_session(&dir_name(&dir), &dir, &argv, &env, size)?
    };
    tmux.configure(cfg, exe)?;
    crate::notify::ensure_watcher(cfg, exe);
    Ok(name)
}

fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Ask a process to exit and wait until it has.
fn terminate(pid: u32) -> Result<()> {
    Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while alive(pid) {
        if Instant::now() > deadline {
            bail!("process {pid} did not exit");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// The keys that work inside a session, shown when one is opened.
/// `full`: the server runs the built-in configuration.
pub fn keys_hint(cfg: &Config, full: bool) -> Option<String> {
    use crate::tmux::key_label;
    if !cfg.show_keys {
        return None;
    }
    let back = key_label(&cfg.detach_key);
    if full && cfg.status_bar {
        // The line under the bar already shows the keys.
        return None;
    }
    Some(if full {
        format!(
            " {back} dashboard  |  Ctrl+B n / p next / previous session  |  Ctrl+B Q quit CC Manager (sessions keep running)"
        )
    } else if cfg.bind_foreign_detach {
        format!(" {back} dashboard  |  this tmux server keeps its own configuration")
    } else {
        " detach from tmux to return to the dashboard".to_string()
    })
}

/// Get the tmux server of a session ready for opening it. Returns the keys to show.
///
/// A server the manager did not start gets the built-in configuration when it hosts
/// nothing but Claude Code sessions; a shared server only gets the detach key.
pub fn prepare_open(
    cfg: &Config,
    exe: &Path,
    session: &Session,
    all: &[Session],
) -> Option<String> {
    let Host::Tmux { socket, .. } = &session.host else {
        return keys_hint(cfg, true);
    };
    let tmux = Tmux::at(socket);
    let hosted = |name: &String| {
        all.iter().any(|s| matches!(&s.host, Host::Tmux { socket: so, session: se, .. } if so == socket && se == name))
    };
    let dedicated = tmux.session_names().iter().all(hosted);
    if cfg.restyle_foreign && dedicated && restyle(cfg, exe, &tmux).is_ok() {
        return keys_hint(cfg, true);
    }
    if cfg.bind_foreign_detach {
        let _ = tmux.run(["bind-key", "-n", &cfg.detach_key, "detach-client"]);
    }
    keys_hint(cfg, false)
}

/// Give another tmux server the configuration of the managed one.
fn restyle(cfg: &Config, exe: &Path, tmux: &Tmux) -> Result<()> {
    let managed = Tmux::managed(cfg);
    managed.write_conf(cfg, exe)?;
    let Some(conf) = &managed.conf else {
        bail!("no configuration")
    };
    // Its own configuration is removed once per server start.
    let done = tmux
        .run(["show", "-sv", "@cc-manager-reset"])
        .unwrap_or_default();
    if done.trim() != "1" {
        tmux.reset_to_defaults()?;
    }
    tmux.configure_with(conf)?;
    tmux.run(["set", "-s", "@cc-manager-reset", "1"])?;
    Ok(())
}

/// How the user came back from an opened session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    /// With the detach key.
    Detached,
    /// The session ended, or could not be opened.
    Ended,
    /// Asked to quit the manager.
    Quit,
    /// Asked for a new name for the tab of the session with this key; the manager
    /// asks for it and opens the session they were in again.
    Rename(String),
}

/// The sessions as the bar inside a session shows them: found, read and put in
/// the order of the tabs.
fn look(cfg: &Config) -> Vec<Session> {
    let mut all = crate::sessions::discover(cfg);
    crate::sessions::fill_modes(&mut all);
    crate::sessions::read_screens(cfg, &mut all);
    crate::sessions::arrange(&mut all, cfg, &State::load());
    all
}

/// Open the session with the given key in this terminal and stay with tmux until the
/// user returns, following the next / previous keys from session to session.
/// Returns how they left and the key of the session they were in last.
///
/// The terminal is on the alternate screen the whole time: every tmux client draws
/// over what is there and leaves its last frame, so one session follows another
/// without a frame of anything else between them. The dashboard is on that screen
/// already; a caller that is not says so with `own_screen`, and it is taken here.
pub fn open(cfg: &Config, exe: &Path, key: &str, own_screen: bool) -> Result<(Left, String)> {
    use crate::tmux::Request;
    let _screen = own_screen.then(crate::screen::Screen::enter).flatten();
    let mut key = key.to_string();
    // Said once in the session that is opened next.
    let mut note: Option<String> = None;
    // The keys of the tmux servers that were made ready in this run.
    let mut ready: HashMap<Option<PathBuf>, Option<String>> = HashMap::new();
    let mut first = true;
    let mut all = look(cfg);
    loop {
        let Some(session) = all.iter().find(|s| s.key == key) else {
            return Ok((Left::Ended, key));
        };
        let Some((tmux, name, _)) = session.tmux(cfg) else {
            bail!("{} runs in another terminal, not in tmux", session.name)
        };
        let server = match &session.host {
            Host::Tmux { socket, .. } => Some(socket.clone()),
            _ => None,
        };
        let hint = ready
            .entry(server)
            .or_insert_with(|| prepare_open(cfg, exe, session, &all))
            .clone();
        let hint = note.take().or(hint);
        if std::mem::take(&mut first) {
            // A request nobody carried out is not for this run.
            tmux.take_request();
        }
        // The bar as it is now, for the first frame; tmux has its own once the
        // command of the bar has run for the new client.
        let ring: Vec<&Session> = all.iter().filter(|s| s.tmux(cfg).is_some()).collect();
        let bar = crate::relay::window_size(0).ok().map(|size| {
            crate::bar::render(
                cfg,
                &ring,
                &|s| s.key == key,
                &crate::usage::known(),
                Some(size.ws_col as usize),
            )
        });
        let mut attach = tmux.attach_command(name, hint.as_deref(), bar.as_deref());
        let status = if crate::relay::wanted(cfg.kitty_keys) {
            crate::relay::status(attach)?
        } else {
            attach.status()?
        };
        if !status.success() {
            tmux.clear_override();
        }
        let request = tmux.take_request();
        // The sessions that can be opened, in the order of the dashboard and the bar
        // as they are now: tabs may have moved and sessions come and gone meanwhile.
        all = look(cfg);
        let ring: Vec<&Session> = all.iter().filter(|s| s.tmux(cfg).is_some()).collect();
        if ring.is_empty() {
            return Ok((Left::Ended, key));
        }
        let here = ring.iter().position(|s| s.key == key).unwrap_or(0);
        let at = |index: usize| ring.get(index).copied();
        let next: Option<&Session> = match request {
            Request::Quit => return Ok((Left::Quit, key)),
            Request::None if status.success() => return Ok((Left::Detached, key)),
            Request::None => return Ok((Left::Ended, key)),
            Request::Next => at((here + 1) % ring.len()),
            Request::Previous => at((here + ring.len() - 1) % ring.len()),
            Request::Open(n) => at(n.wrapping_sub(1)),
            Request::Attention => {
                let waiting = (1..=ring.len())
                    .filter_map(|step| at((here + step) % ring.len()))
                    .find(|s| s.key != key && s.phase().needs_you());
                if waiting.is_none() {
                    note = Some("no other session needs you".into());
                }
                waiting.or(at(here))
            }
            Request::Rename(None) => return Ok((Left::Rename(key.clone()), key)),
            Request::Rename(Some(n)) => match at(n.wrapping_sub(1)) {
                Some(session) => return Ok((Left::Rename(session.key.clone()), key)),
                None => at(here),
            },
        };
        if let Some(session) = next {
            key = session.key.clone();
        }
    }
}

/// Bring a shell of the session to the front, opening one when it has none, so
/// that opening the session shows the shell.
pub fn show_shell(cfg: &Config, session: &Session) -> Result<()> {
    let Some((tmux, name, _)) = session.tmux(cfg) else {
        bail!("{} runs in another terminal, not in tmux", session.name)
    };
    let target = format!("={name}:");
    let format = "#{window_id}\t#{@cc-shell}\t#{window_active}\t#{window_last_flag}";
    let windows = tmux.run(["list-windows", "-t", &target, "-F", format])?;
    // The shell on screen, else the one used last, else any.
    let mut shells: Vec<(u8, &str)> = windows
        .lines()
        .filter_map(|line| {
            let mut f = line.split('\t');
            let (id, shell, active, last) = (f.next()?, f.next()?, f.next()?, f.next()?);
            let rank = match (active, last) {
                ("1", _) => 0,
                (_, "1") => 1,
                _ => 2,
            };
            (!matches!(shell, "" | "0")).then_some((rank, id))
        })
        .collect();
    shells.sort();
    match shells.first() {
        Some((_, id)) => tmux.run(["select-window", "-t", id]).map(|_| ()),
        None => {
            let id = tmux.run([
                "new-window",
                "-t",
                &target,
                "-c",
                &session.cwd,
                "-P",
                "-F",
                "#{window_id}",
            ])?;
            let id = id.trim();
            tmux.run(["set", "-w", "-t", id, "@cc-shell", "1"])?;
            tmux.run(["set", "-w", "-t", id, "remain-on-exit", "off"])?;
            Ok(())
        }
    }
}

/// Start the program of a failed session again, with the command it had.
pub fn restart(cfg: &Config, session: &Session) -> Result<()> {
    let Some((tmux, _, pane)) = session.tmux(cfg) else {
        bail!("{} runs in another terminal, not in tmux", session.name)
    };
    if !session.dead {
        bail!("{} is running", session.name)
    }
    tmux.run(["respawn-pane", "-k", "-t", pane]).map(|_| ())
}

/// End a session. The conversation stays on disk and can be resumed.
pub fn close(cfg: &Config, session: &Session) -> Result<()> {
    match (&session.host, &session.live) {
        (Host::Managed { session: name, .. }, _) => Tmux::managed(cfg).kill_session(name),
        (_, Some(live)) => terminate(live.pid),
        _ => bail!("nothing to close"),
    }?;
    // Its place among the tabs and its name go with it.
    State::update(|state| state.forget(&session.key))
}

/// Move a session that runs elsewhere into the manager: end it there, resume it here.
pub fn take_over(
    cfg: &Config,
    exe: &Path,
    session: &Session,
    size: Option<(u16, u16)>,
) -> Result<String> {
    if matches!(session.host, Host::Managed { .. }) {
        bail!("already managed");
    }
    let Some(live) = &session.live else {
        bail!("session is not running")
    };
    terminate(live.pid)?;
    start(
        cfg,
        exe,
        &StartOptions {
            cwd: PathBuf::from(&live.cwd),
            start: Start::Resume(live.session_id.clone()),
            size,
            ..StartOptions::default()
        },
    )
}
