//! Actions on sessions, shared by the dashboard and the command line.

use crate::{
    config::{self, Config, State},
    recovery,
    sessions::{Host, Session},
    tmux::Tmux,
};
use anyhow::{Result, bail};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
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
    /// The name the session had, for one that is started again: it is told to
    /// Claude Code, while the tab keeps the name it would have without it.
    pub title: Option<String>,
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

/// The name a session is started under, and its other options without a name of
/// their own when this one replaces it. In order: the name that was asked for, the
/// one its conversation has (`title`), one among the options, and the directory's.
/// Claude Code would call a session nobody named by made-up words, and show it
/// under them in Remote Control too.
fn start_name(
    cfg: &Config,
    opts: &StartOptions,
    title: Option<String>,
) -> (Option<String>, Vec<String>) {
    let text = |name: &Option<String>| {
        name.as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_string)
    };
    let own = |arg: &String| arg == "--name" || arg == "-n";
    let said = opts
        .extra_args
        .iter()
        .chain(&cfg.default_args)
        .any(|a| own(a) || a.starts_with("--name="));
    let without_name = || {
        let mut out = Vec::new();
        let mut args = opts.extra_args.iter();
        while let Some(arg) = args.next() {
            match arg {
                arg if own(arg) => drop(args.next()),
                arg if arg.starts_with("--name=") => {}
                arg => out.push(arg.clone()),
            }
        }
        out
    };
    if let Some(name) = text(&opts.name) {
        return (Some(name), without_name());
    }
    if !cfg.real_names {
        return (None, opts.extra_args.clone());
    }
    if let Some(name) = text(&opts.title).or(title) {
        return (Some(name), without_name());
    }
    // The conversation picker says which one it is only later.
    if said || opts.start == Start::Pick {
        return (None, opts.extra_args.clone());
    }
    (Some(dir_name(&opts.cwd)), opts.extra_args.clone())
}

/// The command line a session is started with.
fn command_line(cfg: &Config, opts: &StartOptions) -> Vec<String> {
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
    let title = match &opts.start {
        Start::Continue => crate::projects::last_transcript(&opts.cwd),
        Start::Resume(id) => crate::claude::transcript_path(id, &opts.cwd.to_string_lossy()),
        Start::New | Start::Pick => None,
    }
    .and_then(|transcript| crate::claude::title_of(&transcript));
    let (name, extra_args) = start_name(cfg, opts, title);
    for (flag, value) in [
        ("--model", &model),
        ("--effort", &effort),
        ("--name", &name),
    ] {
        if let Some(value) = value.as_ref().filter(|v| !v.trim().is_empty()) {
            argv.extend([flag.to_string(), value.trim().to_string()]);
        }
    }
    argv.extend(extra_args);
    argv
}

/// Start a Claude Code session in the manager's tmux server. Returns the tmux session name.
pub fn start(cfg: &Config, exe: &Path, opts: &StartOptions) -> Result<String> {
    if !opts.cwd.is_dir() {
        bail!("{} is not a directory", opts.cwd.display());
    }
    let argv = command_line(cfg, opts);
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

/// Whether the Claude Code that sessions are started with has an option.
pub fn claude_has(cfg: &Config, option: &str) -> bool {
    let program = config::expand(&cfg.claude_bin);
    let Ok(help) = Command::new(program)
        .arg("--help")
        .stdin(std::process::Stdio::null())
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&help.stdout).lines().any(|line| {
        // "  -n, --name <name>      Set a display name"
        let options = line.trim_start().split("  ").next().unwrap_or("");
        options.split([' ', ',']).any(|word| word == option)
    })
}

/// The command of the manager session: Claude Code with its last conversation,
/// its name, Remote Control and its permission mode.
fn manager_argv(
    cfg: &Config,
    setup: &config::ManagerSetup,
    (model, effort): (Option<String>, Option<String>),
    continues: bool,
    has: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let given = |flag: &str| cfg.default_args.iter().any(|a| a == flag);
    let mut argv = vec![cfg.claude_bin.clone()];
    argv.extend(cfg.default_args.iter().cloned());
    if continues {
        argv.push("--continue".into());
    }
    if let Some(name) = &setup.name {
        argv.extend(["--name".into(), name.clone()]);
    }
    // Under its name there too, where this Claude Code has Remote Control.
    if setup.remote_control && !given("--remote-control") && has("--remote-control") {
        argv.push("--remote-control".into());
        argv.extend(setup.name.clone());
    }
    if let Some(mode) = setup.mode {
        argv.extend(mode.args());
    }
    // The manager's own model and effort, as for every session.
    for (flag, value) in [("--model", model), ("--effort", effort)] {
        if let Some(value) = value.filter(|_| !given(flag)) {
            argv.extend([flag.to_string(), value]);
        }
    }
    argv
}

/// Start the manager session: the configured command, else Claude Code in the
/// manager directory as it is set up.
pub fn start_manager(
    cfg: &Config,
    state: &State,
    exe: &Path,
    size: Option<(u16, u16)>,
) -> Result<String> {
    let Some(setup) = state.manager(cfg) else {
        bail!(
            "there is no manager session yet: press g to create one, or select a session and press m"
        )
    };
    let dir = setup.dir.clone();
    if !dir.is_dir() {
        bail!("{} is not a directory", dir.display());
    }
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
    let label = setup.name.clone().unwrap_or(dir_name(&dir));
    let name = if cfg.manager.command.is_empty() {
        let argv = manager_argv(
            cfg,
            &setup,
            state.defaults(cfg),
            crate::projects::last_conversation(&dir).is_some(),
            &|option| claude_has(cfg, option),
        );
        tmux.new_session(&label, &dir, &argv, &env, size)?
    } else {
        let mut argv = cfg.manager.command.clone();
        argv[0] = config::expand(&argv[0]).to_string_lossy().into_owned();
        tmux.new_session(&label, &dir, &argv, &env, size)?
    };
    tmux.configure(cfg, exe)?;
    crate::notify::ensure_watcher(cfg, exe);
    Ok(name)
}

/// Where the manager session lives when no directory is named.
pub fn default_manager_dir() -> PathBuf {
    config::data_home().join("cc-manager/manager")
}

/// What to set up of the manager session; `None` leaves a thing as it is.
#[derive(Debug, Clone, Default)]
pub struct ManagerChange {
    pub dir: Option<PathBuf>,
    pub name: Option<String>,
    /// A permission mode by name; an empty text for the one Claude Code is set to.
    pub mode: Option<String>,
    pub remote_control: Option<bool>,
}

/// Create the manager session, or change how it is set up: its directory is made,
/// it gets the manager's rights and the skill, and the next start is as set up here.
/// A manager that is running goes on as it was started.
pub fn setup_manager(
    cfg: &Config,
    exe: &Path,
    change: &ManagerChange,
) -> Result<config::ManagerSetup> {
    if let Some(mode) = change.mode.as_deref().filter(|m| !m.trim().is_empty())
        && crate::status::Mode::named(mode).is_none()
    {
        bail!("{mode} is no permission mode: bypass, auto, accept-edits, plan or manual")
    }
    let before = State::load().manager_dir(cfg);
    let dir = change
        .dir
        .clone()
        .or(before.clone())
        .unwrap_or_else(default_manager_dir);
    std::fs::create_dir_all(&dir)?;
    let dir = dir.canonicalize()?;
    let state = State::update(|state| {
        if before.as_deref() != Some(dir.as_path()) {
            // Another directory is another session.
            state.manager_session_id = None;
        }
        state.manager_cwd = Some(dir.to_string_lossy().into_owned());
        if let Some(name) = &change.name {
            state.manager_name = Some(name.trim().to_string());
        }
        if let Some(mode) = &change.mode {
            state.manager_mode = Some(mode.trim().to_string());
        }
        if let Some(remote) = change.remote_control {
            state.manager_remote = Some(remote);
        }
        state.clone()
    })?;
    crate::role::sync(cfg, exe, &state, before.as_deref())?;
    state
        .manager(cfg)
        .ok_or_else(|| anyhow::anyhow!("the manager session could not be set up"))
}

/// The manager session, when it is there.
pub fn manager_session(cfg: &Config) -> Option<Session> {
    let state = State::load();
    crate::sessions::discover(cfg)
        .into_iter()
        .find(|s| s.is_manager(cfg, &state))
}

/// Start the manager session unless it runs, and stay for as long as it does.
/// This is what the service runs: it ends with an error when the session is gone
/// or its program has failed, and is then started again.
pub fn run_manager(cfg: &Config, exe: &Path) -> Result<()> {
    if manager_session(cfg).is_none() {
        let name = start_manager(cfg, &State::load(), exe, None)?;
        println!("started the manager session {name}");
    }
    // Asked to end (launchd has no other way to stop a service, and `systemctl stop`
    // says it too): the manager session goes with the service, and only it.
    let asked_to_end = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(libc::SIGTERM, asked_to_end.clone())?;
    loop {
        for _ in 0..15 {
            if asked_to_end.load(Ordering::Relaxed) {
                return match manager_session(cfg) {
                    Some(session) => close(cfg, &session),
                    None => Ok(()),
                };
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        match manager_session(cfg) {
            None => bail!("the manager session has ended"),
            Some(session) if session.dead => {
                // What it said goes to the journal; the session makes room for a new one.
                if let Some((tmux, _, pane)) = session.tmux(cfg) {
                    let screen = tmux.capture(pane, false, true).unwrap_or_default();
                    eprintln!("{screen}");
                }
                let _ = close(cfg, &session);
                bail!("the manager session has failed")
            }
            Some(_) => {}
        }
    }
}

/// Ask a process to exit and wait until it has.
fn terminate(pid: u32) -> Result<()> {
    Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .status()?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while crate::sys::alive(pid) {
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
                None,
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

/// Whether the prompt of a Claude Code screen (with its colours, as `capture -e`
/// gives it) is empty: nothing typed, at most the suggestion Claude Code shows dim.
pub fn prompt_is_empty(screen: &str) -> bool {
    let Some(line) = screen.lines().rev().find(|line| {
        let plain = line.trim_start_matches("\u{1b}[39m").trim_start();
        plain.starts_with('❯')
    }) else {
        return false;
    };
    let rest = line.split_once('❯').map_or("", |(_, rest)| rest);
    let rest = rest.trim_start_matches([' ', '\u{a0}']);
    rest.trim().is_empty() || rest.starts_with("\u{1b}[2m")
}

/// Name a session: its tab at once, and the session in Claude Code with `/rename`,
/// so that it has that name in Remote Control and when it is started again. Claude
/// Code is told now when the session sits at an empty prompt, else as soon as it
/// does ([`apply_names`]). An empty name gives the tab Claude Code's name back.
/// Returns whether anything changed.
pub fn rename(cfg: &Config, session: &Session, name: &str) -> Result<bool> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let key = session.key.clone();
    let changed = State::update(|state| match name.is_empty() {
        true => {
            state.pending_names.remove(&key);
            state.labels.remove(&key).is_some()
        }
        false => {
            if cfg.real_names && session.tmux(cfg).is_some() {
                state.pending_names.insert(key.clone(), name.clone());
            }
            state.labels.insert(key.clone(), name.clone()) != Some(name.clone())
        }
    })?;
    apply_names(cfg, std::slice::from_ref(session));
    Ok(changed)
}

/// Tell Claude Code the names that wait for it, for the sessions that sit at an
/// empty prompt now. Cheap when no name waits.
pub fn apply_names(cfg: &Config, sessions: &[Session]) {
    let state = State::load();
    if state.pending_names.is_empty() {
        return;
    }
    for (key, name) in &state.pending_names {
        let Some(session) = sessions.iter().find(|s| s.key == *key) else {
            continue;
        };
        let Some((tmux, _, pane)) = session.tmux(cfg) else {
            continue;
        };
        let at_rest = session
            .live
            .as_ref()
            .is_some_and(|live| live.status.as_deref() == Some("idle"));
        if !at_rest || session.dead || session.asks.is_some() {
            continue;
        }
        // It has the name already: nothing to type.
        let has = session.live.as_ref().is_some_and(|live| {
            live.name.as_deref() == Some(name) && live.name_source.as_deref() == Some("user")
        });
        if !has {
            let screen = tmux.capture(pane, true, false).unwrap_or_default();
            if !prompt_is_empty(&screen) {
                continue;
            }
        }
        // Whoever takes the name out of the list is the one that types it.
        let mine = State::update(|state| state.pending_names.remove(key) == Some(name.clone()));
        if mine.unwrap_or(false) && !has {
            let _ = tmux.send_text(pane, &format!("/rename {name}"), true);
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
    let mut args: Vec<String> = ["respawn-pane", "-k", "-t", pane]
        .map(str::to_string)
        .to_vec();
    // On the conversation it had. The command it was started with may begin another.
    if let Some(saved) = recovery::of(session) {
        let opts = saved.options(cfg, None);
        if opts.start != Start::New && opts.cwd.is_dir() {
            args.extend(["-c".into(), saved.cwd.clone(), "--".into()]);
            args.extend(command_line(cfg, &opts));
        }
    }
    tmux.run(args).map(|_| ())
}

/// End a session, or forget one that does not run. The conversation stays on disk and
/// can be resumed.
pub fn close(cfg: &Config, session: &Session) -> Result<()> {
    if let Some(id) = session.saved() {
        return recovery::forget(cfg, Some(&[id.to_string()])).map(|_| ());
    }
    match (&session.host, &session.live) {
        (Host::Managed { session: name, .. }, _) => Tmux::managed(cfg).kill_session(name),
        (_, Some(live)) => terminate(live.pid),
        _ => bail!("nothing to close"),
    }?;
    recovery::ended(session)?;
    if matches!(session.host, Host::Managed { .. }) {
        Tmux::managed(cfg).end_when_empty();
    }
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
    let started = start(
        cfg,
        exe,
        &StartOptions {
            cwd: PathBuf::from(&live.cwd),
            start: Start::Resume(live.session_id.clone()),
            // Under the name it shows here, which made-up words are not.
            title: Some(session.name.clone()),
            size,
            ..StartOptions::default()
        },
    );
    if started.is_err() {
        // It was ended for this: it can still be brought back.
        recovery::not_moved(&live.session_id)?;
    }
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_starts_under_a_name() {
        let cfg = Config::default();
        let opts =
            |name: Option<&str>, title: Option<&str>, start: Start, extra: &[&str]| StartOptions {
                cwd: PathBuf::from("/work/hyprhue"),
                name: name.map(str::to_string),
                title: title.map(str::to_string),
                start,
                extra_args: extra.iter().map(|a| a.to_string()).collect(),
                ..StartOptions::default()
            };
        let name = |opts: &StartOptions, title: Option<&str>| {
            let (name, extra) = start_name(&cfg, opts, title.map(str::to_string));
            (name.unwrap_or_default(), extra.join(" "))
        };
        // The name that was asked for, before everything else.
        let asked = opts(
            Some(" Night shift "),
            Some("old"),
            Start::Continue,
            &["--name", "x", "-v"],
        );
        assert_eq!(
            name(&asked, Some("title")),
            ("Night shift".into(), "-v".into())
        );
        // A session started again: the name it had, then its conversation's.
        let again = opts(None, Some("Had"), Start::Continue, &["--name=x"]);
        assert_eq!(name(&again, Some("title")), ("Had".into(), String::new()));
        let continued = opts(None, None, Start::Continue, &[]);
        assert_eq!(
            name(&continued, Some("Bulwark Rust rewrite")).0,
            "Bulwark Rust rewrite"
        );
        // Nobody named it: one among its options stays, else the directory's.
        let said = opts(None, None, Start::New, &["-n", "mine"]);
        assert_eq!(name(&said, None), (String::new(), "-n mine".into()));
        assert_eq!(name(&opts(None, None, Start::New, &[]), None).0, "hyprhue");
        // The picker says later which conversation it is.
        assert_eq!(name(&opts(None, None, Start::Pick, &[]), None).0, "");
        // Switched off, only a name that was asked for is passed on.
        let off = Config {
            real_names: false,
            ..Config::default()
        };
        assert_eq!(start_name(&off, &continued, Some("title".into())).0, None);
        assert_eq!(
            start_name(&off, &asked, None).0.as_deref(),
            Some("Night shift")
        );
    }

    #[test]
    fn an_empty_prompt_is_told_from_a_draft() {
        let rule = "\u{1b}[38;5;244m────────";
        let screen =
            |prompt: &str| format!("● done\n{rule}\n{prompt}\n{rule}\n  ⏵⏵ auto mode on\n");
        assert!(prompt_is_empty(&screen("\u{1b}[39m❯\u{a0}")));
        assert!(prompt_is_empty(&screen("❯ ")));
        // What Claude Code suggests is shown dim and is not typed.
        assert!(prompt_is_empty(&screen(
            "\u{1b}[39m❯\u{a0}\u{1b}[2mTry \"fix typecheck errors\"\u{1b}[0m"
        )));
        assert!(!prompt_is_empty(&screen("\u{1b}[39m❯\u{a0}a draft")));
        assert!(!prompt_is_empty(&screen("❯ /rename")));
        // No prompt on screen: a question, a menu, another program.
        assert!(!prompt_is_empty(
            "Trust this folder?\n ❯ No, exit\n   Yes\n"
        ));
        assert!(!prompt_is_empty("just text\n"));
    }

    #[test]
    fn a_conversation_has_the_name_given_last() {
        let dir = std::env::temp_dir().join(format!("ccm-title-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.jsonl");
        let write = |lines: &[&str]| std::fs::write(&file, lines.join("\n") + "\n").unwrap();
        write(&[r#"{"type":"user","message":"custom-title is a word here"}"#]);
        assert_eq!(crate::claude::title_of(&file), None);
        write(&[
            r#"{"type":"ai-title","aiTitle":"Made by Claude","sessionId":"x"}"#,
            r#"{"type":"assistant"}"#,
        ]);
        assert_eq!(
            crate::claude::title_of(&file).as_deref(),
            Some("Made by Claude")
        );
        write(&[
            r#"{"type":"custom-title","customTitle":"first","sessionId":"x"}"#,
            r#"{"type":"custom-title","customTitle":"Second Name","sessionId":"x"}"#,
            r#"{"type":"ai-title","aiTitle":"Made by Claude","sessionId":"x"}"#,
        ]);
        assert_eq!(
            crate::claude::title_of(&file).as_deref(),
            Some("Second Name")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_manager_starts_as_it_is_set_up() {
        use crate::status::Mode;
        let cfg = Config::default();
        let mut setup = config::ManagerSetup {
            dir: PathBuf::from("/m"),
            name: Some("Night Shift".into()),
            mode: Some(Mode::Bypass),
            remote_control: true,
        };
        let words = |argv: Vec<String>| argv[1..].join(" ");
        assert_eq!(
            words(manager_argv(
                &cfg,
                &setup,
                (Some("opus".into()), None),
                true,
                &|_| true
            )),
            "--continue --name Night Shift --remote-control Night Shift \
             --dangerously-skip-permissions --model opus"
        );
        // A Claude Code without Remote Control is started without it.
        assert_eq!(
            words(manager_argv(&cfg, &setup, (None, None), false, &|_| false)),
            "--name Night Shift --dangerously-skip-permissions"
        );
        // No name, the mode Claude Code is set to, no Remote Control: nothing is said.
        setup.name = None;
        setup.mode = None;
        assert_eq!(
            words(manager_argv(&cfg, &setup, (None, None), false, &|_| true)),
            "--remote-control"
        );
        setup.mode = Some(Mode::Plan);
        setup.remote_control = false;
        assert_eq!(
            words(manager_argv(
                &cfg,
                &setup,
                (None, Some("high".into())),
                false,
                &|_| true
            )),
            "--permission-mode plan --effort high"
        );
        // The modes by the names the manager and Claude Code have for them.
        for (text, mode) in [
            ("bypass", Mode::Bypass),
            ("accept-edits", Mode::AcceptEdits),
            ("Accept Edits", Mode::AcceptEdits),
            ("acceptEdits", Mode::AcceptEdits),
            ("manual", Mode::Manual),
            ("plan", Mode::Plan),
            ("auto", Mode::Auto),
        ] {
            assert_eq!(Mode::named(text), Some(mode), "{text}");
        }
        assert_eq!(Mode::named("yolo"), None);
    }
}
