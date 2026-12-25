//! CC Manager: one terminal for all Claude Code sessions.

mod fmt;
mod tui;

use anyhow::{Result, bail};
use cc_manager_core::{
    bar, claude,
    config::{self, Config, Place, State},
    keys, notify,
    ops::{self, Start, StartOptions},
    projects, recovery, role, service,
    sessions::{self, Session, StatsCache},
    status::{Mode, Phase},
    tmux::Tmux,
    usage::{self, Meter},
};
use clap::{CommandFactory, Parser, Subcommand};
use serde_json::json;
use std::{io::Write, process::ExitCode};

#[derive(Parser)]
#[command(name = "cc-manager", version, about, long_about = None)]
#[command(after_help = "Without a command the dashboard opens.")]
struct Cli {
    /// Configuration file
    #[arg(long, global = true, value_name = "FILE", env = "CC_MANAGER_CONFIG", value_hint = clap::ValueHint::FilePath)]
    config: Option<std::path::PathBuf>,
    #[command(subcommand)]
    command: Option<Cmd>,
}

#[derive(Subcommand)]
enum ManagerCmd {
    /// Create the manager session, or change how it starts
    Setup {
        /// Its name: of the tab, in Claude Code and in Remote Control
        #[arg(short, long)]
        name: Option<String>,
        /// Its directory; it is made when it is not there
        #[arg(short, long, value_hint = clap::ValueHint::DirPath)]
        dir: Option<std::path::PathBuf>,
        /// Its permission mode; `default` is the one Claude Code is set to
        #[arg(short, long, value_parser = ["default", "manual", "accept-edits", "plan", "auto", "bypass"])]
        mode: Option<String>,
        /// Start it with Remote Control (the default) or without
        #[arg(long, value_name = "ON", num_args = 0..=1, default_missing_value = "true")]
        remote_control: Option<bool>,
        /// Start it at login with a service (systemd user service, on macOS a launchd agent)
        #[arg(long)]
        service: bool,
        /// Do not start it now
        #[arg(long, conflicts_with = "service")]
        no_start: bool,
    },
    /// Start the manager session when it is not running
    Start,
    /// Close the manager session
    Stop,
    /// Start the manager session and stay until it ends: what the service runs
    Run,
    /// The service that starts the manager session at login (systemd, on macOS launchd)
    Service {
        #[arg(value_enum, default_value = "status")]
        action: ServiceAction,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
enum ServiceAction {
    /// Install it, start it now and at every login
    On,
    /// Stop it, which closes the manager session, and remove it
    Off,
    Status,
}

#[derive(Subcommand)]
enum Cmd {
    /// List the running sessions
    #[command(visible_alias = "ls")]
    List {
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
    /// Start a session in a directory or a known project
    New {
        /// Directory or project name (default: the current directory)
        #[arg(value_hint = clap::ValueHint::DirPath)]
        dir: Option<String>,
        /// Name of the session
        #[arg(short, long)]
        name: Option<String>,
        /// Continue the latest conversation of the directory. This is what happens
        /// anyway when the directory has one
        #[arg(short = 'c', long = "continue", conflicts_with_all = ["resume", "fresh"])]
        cont: bool,
        /// Start a new conversation even when the directory has one
        #[arg(short, long, conflicts_with = "resume")]
        fresh: bool,
        /// Resume a conversation by id; without an id Claude Code shows its picker
        #[arg(short, long, value_name = "ID", num_args = 0..=1, default_missing_value = "")]
        resume: Option<String>,
        /// Model of the session
        #[arg(short, long)]
        model: Option<String>,
        /// Effort of the session
        #[arg(short, long, value_parser = ["low", "medium", "high", "xhigh", "max"])]
        effort: Option<String>,
        /// Open the session after starting it
        #[arg(short, long)]
        attach: bool,
        /// Make the session the manager
        #[arg(long)]
        manager: bool,
        /// Further arguments for claude, after `--`
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// Open a session in this terminal
    #[command(visible_alias = "a")]
    Attach { session: String },
    /// Close a session; its conversation stays on disk
    Close { session: String },
    /// Move a session from another terminal here: it is ended there and resumed here
    TakeOver { session: String },
    /// Type a prompt into a session
    Send {
        session: String,
        /// The text to send
        #[arg(required = true)]
        text: Vec<String>,
        /// Type the text but do not submit it
        #[arg(long)]
        no_enter: bool,
    },
    /// Name the tab of a session; Claude Code's own name for it stays
    Rename {
        session: String,
        /// The name; without one the tab has Claude Code's name again
        name: Vec<String>,
        /// The tmux server `session` is a session of (the keys of the bar use this)
        #[arg(long, hide = true)]
        socket: Option<std::path::PathBuf>,
    },
    /// Move the tab of a session
    Move {
        session: String,
        /// left, right, first, last, or the place counted from 1
        to: String,
        /// The tmux server `session` is a session of (the keys of the bar use this)
        #[arg(long, hide = true)]
        socket: Option<std::path::PathBuf>,
        /// Both are places in the bar: a tab was dropped on another
        #[arg(long, hide = true)]
        bar: bool,
    },
    /// Show or set the model and effort of new sessions
    ///
    /// A session gets them when its start names none. A switch with /model inside one
    /// session does not change them.
    Defaults {
        /// The model, or `none` for Claude Code's own choice
        #[arg(short, long)]
        model: Option<String>,
        /// The effort, or `none` for Claude Code's own choice
        #[arg(short, long, value_parser = ["none", "low", "medium", "high", "xhigh", "max"])]
        effort: Option<String>,
        /// Take both from the configuration file again
        #[arg(long, conflicts_with_all = ["model", "effort"])]
        reset: bool,
    },
    /// List the keys of the dashboard and of a session
    Keys,
    /// Watch the sessions in the background and send the notifications
    ///
    /// It also keeps the list of open sessions for after a restart. It is started by
    /// the dashboard and by the commands that start sessions; only one runs.
    Watch {
        /// Print every notification and why one was not sent
        #[arg(short, long)]
        verbose: bool,
    },
    /// Start the program of a failed session again
    Restart { session: String },
    /// Print the screen of a session
    Peek {
        session: String,
        /// Number of lines from the bottom of the screen
        #[arg(short, long, default_value_t = 40)]
        lines: usize,
    },
    /// Show the manager session, make a session the manager, or set one up
    #[command(args_conflicts_with_subcommands = true)]
    Manager {
        #[command(subcommand)]
        action: Option<ManagerCmd>,
        /// The session to make the manager
        session: Option<String>,
        /// No session is the manager
        #[arg(long, conflicts_with = "session")]
        clear: bool,
    },
    /// Show the usage limits of the account
    Usage {
        /// Print JSON
        #[arg(long)]
        json: bool,
        /// Ask the server now instead of using recent numbers
        #[arg(long)]
        refresh: bool,
        /// Format for the tmux status bar
        #[arg(long, hide = true)]
        tmux: bool,
    },
    /// Start the sessions again that ended without you: in a crash, a restart, a power cut
    Restore {
        /// Only these, by name, directory or the start of the id; without one, all of them
        #[arg(value_name = "SESSION")]
        sessions: Vec<String>,
        /// Only list them
        #[arg(long)]
        list: bool,
        /// Forget them; their conversations stay on disk
        #[arg(long, conflicts_with = "list")]
        forget: bool,
    },
    /// Print how an agent runs the sessions with cc-manager; the manager session is told this
    Guide,
    /// Called by Claude Code in the manager session
    #[command(hide = true)]
    Hook { event: String },
    /// Print the session tabs for the tmux status bar
    #[command(hide = true)]
    StatusLine {
        /// Socket of the tmux server the bar belongs to
        #[arg(long)]
        socket: Option<std::path::PathBuf>,
        #[arg(long, default_value = "")]
        current: String,
        /// Width of the terminal; the tabs are fitted to it
        #[arg(long)]
        width: Option<usize>,
        /// While a tab is dragged in the bar: its number, and the number of the tab it is over
        #[arg(long, default_value = "")]
        drag: String,
        #[arg(long, default_value = "")]
        drop: String,
    },
    /// Print a shell completion script
    Completions { shell: clap_complete::Shell },
}

fn load_sessions(cfg: &Config, with_stats: bool) -> Vec<Session> {
    let mut list = recovery::look(cfg);
    list.retain(|session| session.saved().is_none());
    if with_stats {
        StatsCache::default().fill(&mut list);
    }
    sessions::read_screens(cfg, &mut list);
    sessions::arrange(&mut list, cfg, &State::load());
    list
}

fn list(cfg: &Config, as_json: bool) -> Result<()> {
    let state = State::load();
    let list = load_sessions(cfg, true);
    if as_json {
        let items: Vec<_> = list
            .iter()
            .map(|s| {
                json!({
                    "name": s.name,
                    "status": s.status(),
                    "state": s.phase().label(),
                    "waiting_for": match s.phase() {
                        Phase::NeedsYou(what) => Some(what),
                        _ => None,
                    },
                    "mode": s.mode(),
                    "shells": s.shells,
                    "cwd": s.cwd,
                    "host": s.host_label(),
                    "tmux": s.tmux_session(),
                    "manager": s.is_manager(cfg, &state),
                    "pid": s.live.as_ref().map(|l| l.pid),
                    "session_id": s.live.as_ref().map(|l| l.session_id.clone()),
                    "model": s.stats.model,
                    "effort": s.stats.effort,
                    "context_tokens": s.stats.context,
                    "tokens": s.stats.total(),
                    "stats": s.stats,
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&items)?);
        return Ok(());
    }
    let rows: Vec<[String; 8]> = list
        .iter()
        .map(|s| {
            let star = if s.is_manager(cfg, &state) { "*" } else { "" };
            [
                format!("{}{star}", s.name),
                match s.mode() {
                    Some(mode @ Mode::Plan) => format!("{} · {}", s.phase().label(), mode.label()),
                    _ => s.phase().label(),
                },
                s.stats
                    .model
                    .as_deref()
                    .map(claude::model_name)
                    .unwrap_or_default(),
                s.stats.effort.clone().unwrap_or_default(),
                fmt::tokens(s.stats.context),
                fmt::tokens(s.stats.total()),
                s.tmux_session().map_or(s.host_label().to_string(), |t| {
                    format!("{}:{t}", s.host_label())
                }),
                config::tilde(&s.cwd),
            ]
        })
        .collect();
    let head = [
        "NAME",
        "STATUS",
        "MODEL",
        "EFFORT",
        "CONTEXT",
        "TOKENS",
        "HOST",
        "DIRECTORY",
    ];
    let width = |i: usize| {
        rows.iter()
            .map(|r| r[i].chars().count())
            .chain([head[i].len()])
            .max()
            .unwrap_or(0)
    };
    let widths: Vec<usize> = (0..8).map(width).collect();
    let print = |cells: Vec<&str>| {
        let line: Vec<String> = cells
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c:<w$}", w = widths[i]))
            .collect();
        println!("{}", line.join("  ").trim_end());
    };
    print(head.to_vec());
    for row in &rows {
        print(row.iter().map(String::as_str).collect());
    }
    // Not among the rows, which are the sessions that run.
    let hint = match recovery::lost(cfg).len() {
        0 => return Ok(()),
        1 => "1 session ended without you: `cc-manager restore` starts it again".to_string(),
        n => format!("{n} sessions ended without you: `cc-manager restore` starts them again"),
    };
    eprintln!("{hint}, with --list it only says which");
    Ok(())
}

/// `cc-manager restore`
fn restore(
    cfg: &Config,
    exe: &std::path::Path,
    names: &[String],
    only_list: bool,
    forget: bool,
) -> Result<()> {
    // The ones that do not run, and the ones whose program has failed: those have a
    // tab still, so they are closed and not forgotten.
    let mut waiting = recovery::look_until_settled(cfg);
    waiting.retain(|s| s.saved().is_some() || (s.dead && !forget && recovery::of(s).is_some()));
    let id = |session: &Session| match session.saved() {
        Some(id) => Some(id.to_string()),
        None => recovery::of(session).map(|saved| saved.session_id),
    };
    if !names.is_empty() {
        let mut named = Vec::new();
        for name in names {
            named.push(sessions::find(&waiting, name)?.key.clone());
        }
        waiting.retain(|session| named.contains(&session.key));
    }
    if waiting.is_empty() {
        println!("every session that was not closed is running");
        return Ok(());
    }
    if only_list {
        for session in &waiting {
            println!(
                "{}\t{}\t{}\t{}",
                session.name,
                session.cwd,
                id(session).unwrap_or_default(),
                match session.last_change() {
                    Some(ms) => format!("ran until {}", fmt::since((ms / 1000) as i64)),
                    None => session.phase().label(),
                }
            );
        }
        return Ok(());
    }
    let ids: Vec<String> = waiting.iter().filter_map(id).collect();
    if forget {
        println!("forgot {} sessions", recovery::forget(cfg, Some(&ids))?);
        return Ok(());
    }
    let done = recovery::restore(cfg, exe, None, Some(&ids))?;
    println!("{}", done.summary());
    for name in &done.started {
        println!("{name}");
    }
    match done.failed.is_empty() {
        true => Ok(()),
        false => bail!("some sessions could not be started; they stay remembered"),
    }
}

/// The session a command names: by anything `find` knows, or as the session of
/// one tmux server.
fn pick<'a>(
    cfg: &Config,
    list: &'a [Session],
    session: &str,
    socket: Option<&std::path::Path>,
) -> Result<&'a Session> {
    match socket {
        Some(socket) => sessions::find_in_tmux(list, cfg, socket, session),
        None => sessions::find(list, session).or_else(|error| {
            let lost: Vec<Session> = recovery::lost(cfg).iter().map(|s| s.row()).collect();
            let Ok(one) = sessions::find(&lost, session) else {
                return Err(error);
            };
            bail!(
                "{} does not run: `cc-manager restore` with its name starts it again",
                one.name
            )
        }),
    }
}

/// How the manager session is set up, and its service.
fn print_setup(cfg: &Config, setup: &config::ManagerSetup) {
    let on_off = |on: bool| if on { "on" } else { "off" };
    println!("directory\t{}", setup.dir.display());
    println!("name\t{}", setup.name.as_deref().unwrap_or("-"));
    println!(
        "mode\t{}",
        setup.mode.map_or("default", |mode| mode.label())
    );
    println!("remote control\t{}", on_off(setup.remote_control));
    let service = service::status(cfg);
    println!(
        "service\t{}",
        match (service.installed, service.enabled, service.active) {
            (false, ..) => "off".to_string(),
            (true, enabled, active) => format!(
                "{}, {}{}",
                if enabled {
                    "starts at login"
                } else {
                    "not enabled"
                },
                if active { "running" } else { "not running" },
                if service.lingering || !enabled || !service.can_linger {
                    ""
                } else {
                    " (at boot too after `loginctl enable-linger`)"
                }
            ),
        }
    );
}

fn manager_command(cfg: &Config, exe: &std::path::Path, action: ManagerCmd) -> Result<()> {
    match action {
        ManagerCmd::Setup {
            name,
            dir,
            mode,
            remote_control,
            service: as_service,
            no_start,
        } => {
            let change = ops::ManagerChange {
                dir: dir.map(|dir| config::expand(&dir.to_string_lossy())),
                name,
                mode: mode.map(|mode| match mode.as_str() {
                    "default" => String::new(),
                    _ => mode,
                }),
                remote_control,
            };
            let setup = ops::setup_manager(cfg, exe, &change)?;
            if as_service {
                service::install(cfg, exe)?;
            } else if !no_start && ops::manager_session(cfg).is_none() {
                ops::start_manager(cfg, &State::load(), exe, None)?;
            }
            print_setup(cfg, &setup);
            Ok(())
        }
        ManagerCmd::Start => {
            match ops::manager_session(cfg) {
                Some(session) => println!("{}\talready running", session.name),
                None => println!("{}", ops::start_manager(cfg, &State::load(), exe, None)?),
            }
            Ok(())
        }
        ManagerCmd::Stop => match ops::manager_session(cfg) {
            Some(session) => ops::close(cfg, &session),
            None => Ok(()),
        },
        ManagerCmd::Run => ops::run_manager(cfg, exe),
        ManagerCmd::Service { action } => {
            match action {
                ServiceAction::On => {
                    if State::load().manager(cfg).is_none() {
                        bail!(
                            "there is no manager session yet: `cc-manager manager setup` creates one"
                        )
                    }
                    service::install(cfg, exe)?;
                }
                ServiceAction::Off => service::remove(cfg)?,
                ServiceAction::Status => {}
            }
            let status = service::status(cfg);
            println!(
                "{}\t{}\t{}\t{}",
                service::unit_name(cfg),
                if status.installed {
                    "installed"
                } else {
                    "not installed"
                },
                if status.enabled {
                    "starts at login"
                } else {
                    "not enabled"
                },
                if status.active {
                    "running"
                } else {
                    "not running"
                },
            );
            Ok(())
        }
    }
}

fn attach(cfg: &Config, key: &str) -> Result<()> {
    let (left, _) = ops::open(cfg, &std::env::current_exe()?, key, true)?;
    if left == ops::Left::Ended {
        bail!("the session has ended");
    }
    Ok(())
}

fn meter_text(label: &str, meter: Option<Meter>) -> String {
    match meter {
        Some(m) => {
            let reset = m
                .resets_at
                .filter(|r| *r > cc_manager_core::now())
                .map(|r| format!(", resets {}", fmt::reset(r)))
                .unwrap_or_default();
            format!("{label}: {:.0}%{reset}", m.current())
        }
        None => format!("{label}: n/a"),
    }
}

fn usage_command(cfg: &Config, as_json: bool, refresh: bool, tmux: bool) -> Result<()> {
    let usage = usage::current(cfg, refresh);
    if tmux {
        print!("{}", bar::usage_text(&usage));
    } else if as_json {
        println!("{}", serde_json::to_string_pretty(&usage)?);
    } else {
        println!("{}", meter_text("Session (5 h)", usage.five_hour));
        println!("{}", meter_text("Week", usage.seven_day));
        for scoped in &usage.scoped {
            let label = match scoped.group.as_str() {
                "weekly" => format!("{} (week)", scoped.name),
                "session" => format!("{} (5 h)", scoped.name),
                _ => scoped.name.clone(),
            };
            println!("{}", meter_text(&label, Some(scoped.meter)));
        }
        if usage.read_at > 0 {
            println!("Read {} from {}", fmt::since(usage.read_at), usage.source);
        }
        if let Some(error) = &usage.error {
            eprintln!("usage endpoint: {error}");
        }
    }
    Ok(())
}

/// The left side of the tmux status bar: one tab per managed session.
fn status_line(
    cfg: &Config,
    socket: Option<&std::path::Path>,
    current: &str,
    width: Option<usize>,
    drag: Option<(usize, usize)>,
) {
    let own = Tmux::managed(cfg).socket_path();
    let real = |p: &std::path::Path| p.canonicalize().unwrap_or(p.to_path_buf());
    let wanted = real(socket.unwrap_or(&own));
    // The bar is drawn as long as a session is on screen: it keeps the watcher up.
    if let Ok(exe) = std::env::current_exe() {
        notify::ensure_watcher(cfg, &exe);
    }
    // Every session that can be opened, in the order the next / previous keys follow.
    let mut list = sessions::discover(cfg);
    // The bar is drawn while a session is on screen, so the list of open sessions stays current.
    recovery::observe(cfg, &State::load(), &list);
    sessions::fill_modes(&mut list);
    sessions::read_screens(cfg, &mut list);
    // A name given while its session was busy is told to it now.
    ops::apply_names(cfg, &list);
    sessions::arrange(&mut list, cfg, &State::load());
    list.retain(|s| s.tmux(cfg).is_some());
    let here = |s: &Session| match &s.host {
        sessions::Host::Managed { session, .. } => real(&own) == wanted && session == current,
        sessions::Host::Tmux {
            socket, session, ..
        } => real(socket) == wanted && session == current,
        sessions::Host::External | sessions::Host::Saved { .. } => false,
    };
    let ring: Vec<&Session> = list.iter().collect();
    // One line, and at once: tmux draws it as soon as it is there.
    println!(
        "{}",
        bar::render(cfg, &ring, &here, &usage::known(), width, drag)
    );
    let _ = std::io::stdout().flush();
    // The account is asked for the usage after the bar is out, so that the bar never
    // waits for an answer; the next one has the new figures.
    if width.is_some() {
        usage::current(cfg, false);
    }
}

/// Claude Code runs this in the manager session: at its start to tell it how to run sessions, and before a
/// shell command to refuse one that starts a session past CC Manager.
fn hook(cfg: &Config, event: &str) {
    use std::io::{IsTerminal, Read};
    let mut input = String::new();
    if !std::io::stdin().is_terminal() {
        let _ = std::io::stdin().read_to_string(&mut input);
    }
    let input: serde_json::Value = serde_json::from_str(&input).unwrap_or_default();
    let dir = std::env::var_os("CLAUDE_PROJECT_DIR")
        .map(std::path::PathBuf::from)
        .or_else(|| input["cwd"].as_str().map(std::path::PathBuf::from));
    if !role::is_manager(
        cfg,
        &State::load(),
        input["session_id"].as_str(),
        dir.as_deref(),
    ) {
        return;
    }
    match event {
        "session-start" => print!("{}", role::GUIDE),
        "pre-tool-use" if cfg.manager.strict => {
            let command = input["tool_input"]["command"].as_str().unwrap_or_default();
            if input["tool_name"] == "Bash" && role::starts_session_elsewhere(command) {
                eprintln!("{}", role::REFUSAL);
                std::process::exit(2);
            }
        }
        _ => {}
    }
}

fn run(cli: Cli) -> Result<()> {
    let cfg = Config::load(cli.config.as_deref())?;
    let exe = std::env::current_exe()?;
    let Some(command) = cli.command else {
        return tui::run(cfg);
    };
    match command {
        Cmd::List { json } => list(&cfg, json),
        Cmd::Restore {
            sessions,
            list,
            forget,
        } => restore(&cfg, &exe, &sessions, list, forget),
        Cmd::Guide => {
            print!("{}", role::GUIDE);
            Ok(())
        }
        Cmd::Hook { event } => {
            hook(&cfg, &event);
            Ok(())
        }
        Cmd::New {
            dir,
            name,
            cont: _,
            fresh,
            resume,
            model,
            effort,
            attach: open,
            manager,
            args,
        } => {
            let cwd = match dir {
                Some(dir) => projects::resolve(&cfg, &dir)?,
                None => std::env::current_dir()?,
            };
            // A directory that has a conversation goes on with it, so the work can
            // continue at once. Not while a session is on that conversation already.
            let start = match resume {
                Some(id) if id.is_empty() => Start::Pick,
                Some(id) => Start::Resume(id),
                None if fresh || projects::last_conversation(&cwd).is_none() => Start::New,
                None => match sessions::running_in(&sessions::discover(&cfg), &cwd) {
                    Some(running) => {
                        eprintln!(
                            "{} already runs in this directory: this session starts a new conversation",
                            running.name
                        );
                        Start::New
                    }
                    None => Start::Continue,
                },
            };
            let options = StartOptions {
                cwd: cwd.clone(),
                name,
                title: None,
                start,
                model,
                effort,
                extra_args: args,
                size: None,
            };
            let session = ops::start(&cfg, &exe, &options)?;
            if manager {
                let mut state = State::load();
                let before = state.manager_dir(&cfg);
                state.manager_session_id = None;
                state.manager_cwd = Some(cwd.to_string_lossy().into_owned());
                state.save()?;
                role::sync(&cfg, &exe, &state, before.as_deref())?;
            }
            println!("{session}\t{}", cwd.display());
            if open {
                attach(&cfg, &format!("managed:{session}"))?;
            }
            Ok(())
        }
        Cmd::Attach { session } => {
            let list = load_sessions(&cfg, false);
            attach(&cfg, &sessions::find(&list, &session)?.key)
        }
        Cmd::Rename {
            session,
            name,
            socket,
        } => {
            let list = load_sessions(&cfg, false);
            let found = pick(&cfg, &list, &session, socket.as_deref())?;
            let name = name
                .join(" ")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            ops::rename(&cfg, found, &name)?;
            match name.is_empty() {
                true => println!("{} has its own name again", found.own_name),
                false => println!("{} is now named {name}", found.own_name),
            }
            Ok(())
        }
        Cmd::Move {
            session,
            to,
            socket,
            bar,
        } => {
            let state = State::load();
            let list = load_sessions(&cfg, false);
            let shown = sessions::movable(&list, &cfg, &state);
            let (found, place) = if bar {
                // The places the bar numbers: the sessions that can be opened.
                let tabs: Vec<&Session> = list.iter().filter(|s| s.tmux(&cfg).is_some()).collect();
                let tab = |text: &str| {
                    let place: usize = text.parse()?;
                    tabs.get(place.wrapping_sub(1))
                        .copied()
                        .ok_or_else(|| anyhow::anyhow!("the bar has no tab {place}"))
                };
                let (from, onto) = (tab(&session)?, tab(&to)?);
                let place = match onto.is_manager(&cfg, &state) {
                    true => Place::First,
                    false => Place::Onto(onto.key.clone()),
                };
                (from, place)
            } else {
                let place = match to.as_str() {
                    "left" | "up" => Place::Left,
                    "right" | "down" => Place::Right,
                    "first" => Place::First,
                    "last" => Place::Last,
                    other => match other.parse::<usize>() {
                        Ok(place) if place > 0 => Place::At(place),
                        _ => bail!("'{to}' is not left, right, first, last or a place from 1"),
                    },
                };
                (pick(&cfg, &list, &session, socket.as_deref())?, place)
            };
            if found.is_manager(&cfg, &state) {
                bail!("the manager stays first");
            }
            let key = found.key.clone();
            State::update(|state| state.place(&shown, &key, &place))?;
            Ok(())
        }
        Cmd::Defaults {
            model,
            effort,
            reset,
        } => {
            // `none` is kept as an empty text: Claude Code decides.
            let given = |value: Option<String>| value.map(|v| v.replace("none", ""));
            let (model, effort) = (given(model), given(effort));
            let state = State::update(|state| {
                if reset {
                    (state.default_model, state.default_effort) = (None, None);
                }
                if model.is_some() {
                    state.default_model = model.clone();
                }
                if effort.is_some() {
                    state.default_effort = effort.clone();
                }
                state.clone()
            })?;
            let (model, effort) = state.defaults(&cfg);
            let line = |what: &str, value: Option<String>, set: &Option<String>| {
                let from = match set {
                    Some(_) => "set in the manager",
                    None => "from the configuration file",
                };
                let value = value.unwrap_or_else(|| "Claude Code's own".into());
                println!("{what:<7}{value}  ({from})");
            };
            line("model", model, &state.default_model);
            line("effort", effort, &state.default_effort);
            Ok(())
        }
        Cmd::Keys => {
            let print = |title: &str, entries: Vec<keys::Entry>| {
                println!("{title}");
                for entry in entries {
                    println!("  {:<26}{}", entry.keys, entry.what);
                }
            };
            keys::keymap(&cfg)?;
            print("In the dashboard", keys::dashboard(&cfg));
            println!();
            print("Inside a session", keys::session(&cfg));
            println!();
            println!("Actions for [keys] in the configuration file:");
            for binding in keys::DASHBOARD {
                println!("  {:<14}{:<16}{}", binding.name, binding.keys, binding.what);
            }
            Ok(())
        }
        Cmd::Watch { verbose } => {
            let file = cfg.file.clone();
            notify::watch(move || Config::load(file.as_deref()), verbose)
        }
        Cmd::Restart { session } => {
            let list = load_sessions(&cfg, false);
            let found = sessions::find(&list, &session)?;
            ops::restart(&cfg, found)?;
            println!("started {} again", found.name);
            Ok(())
        }
        Cmd::Close { session } => {
            let list = load_sessions(&cfg, false);
            let found = sessions::find(&list, &session)?;
            ops::close(&cfg, found)?;
            println!("closed {}", found.name);
            Ok(())
        }
        Cmd::TakeOver { session } => {
            let list = load_sessions(&cfg, false);
            let found = sessions::find(&list, &session)?;
            let name = ops::take_over(&cfg, &exe, found, None)?;
            println!("{name}\t{}", found.cwd);
            Ok(())
        }
        Cmd::Send {
            session,
            text,
            no_enter,
        } => {
            let list = load_sessions(&cfg, false);
            let found = sessions::find(&list, &session)?;
            let Some((tmux, _, pane)) = found.tmux(&cfg) else {
                bail!("{} runs in another terminal, not in tmux", found.name)
            };
            tmux.send_text(pane, &text.join(" "), !no_enter)
        }
        Cmd::Peek { session, lines } => {
            let list = load_sessions(&cfg, false);
            let found = sessions::find(&list, &session)?;
            let Some((tmux, _, pane)) = found.tmux(&cfg) else {
                bail!("{} runs in another terminal, not in tmux", found.name)
            };
            let screen = tmux.capture(pane, false, found.dead)?;
            let all: Vec<&str> = screen.trim_end().lines().collect();
            println!("{}", all[all.len().saturating_sub(lines)..].join("\n"));
            Ok(())
        }
        Cmd::Manager {
            action: Some(action),
            ..
        } => manager_command(&cfg, &exe, action),
        Cmd::Manager {
            session,
            clear,
            action: None,
        } => {
            let mut state = State::load();
            let before = state.manager_dir(&cfg);
            let list = load_sessions(&cfg, false);
            if clear {
                state.manager_session_id = None;
                state.manager_cwd = None;
                state.save()?;
            } else if let Some(query) = session {
                let found = sessions::find(&list, &query)?;
                state.manager_session_id = found.live.as_ref().map(|l| l.session_id.clone());
                state.manager_cwd = Some(found.cwd.clone());
                state.save()?;
            }
            role::sync(&cfg, &exe, &state, before.as_deref())?;
            match list.iter().find(|s| s.is_manager(&cfg, &state)) {
                Some(s) => println!("{}\t{}\t{}", s.name, s.status(), s.cwd),
                None => match state.manager_dir(&cfg) {
                    Some(dir) => println!("not running\t{}", dir.display()),
                    None => println!("no manager session: `cc-manager manager setup` creates one"),
                },
            }
            if let Some(setup) = state.manager(&cfg) {
                print_setup(&cfg, &setup);
            }
            Ok(())
        }
        Cmd::Usage {
            json,
            refresh,
            tmux,
        } => usage_command(&cfg, json, refresh, tmux),
        Cmd::StatusLine {
            socket,
            current,
            width,
            drag,
            drop,
        } => {
            // A drag that is over the name of the manager or outside the tabs has no number.
            let dragged = drag.parse().ok().zip(drop.parse().ok());
            status_line(
                &cfg,
                socket.as_deref(),
                &current,
                width.filter(|w| *w > 0),
                dragged,
            );
            Ok(())
        }
        Cmd::Completions { shell } => {
            clap_complete::generate(
                shell,
                &mut Cli::command(),
                "cc-manager",
                &mut std::io::stdout(),
            );
            Ok(())
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // A command that only prints ends quietly when its reader goes, as with `| head`.
    // The others hold a terminal or a session and see a closed pipe as an error.
    if matches!(
        cli.command,
        Some(
            Cmd::List { .. }
                | Cmd::Peek { .. }
                | Cmd::Usage { .. }
                | Cmd::Guide
                | Cmd::Manager {
                    action: None
                        | Some(
                            ManagerCmd::Setup { .. }
                                | ManagerCmd::Start
                                | ManagerCmd::Service { .. }
                        ),
                    ..
                }
        )
    ) {
        cc_manager_core::quiet_pipe();
    }
    match run(cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cc-manager: {error:#}");
            ExitCode::FAILURE
        }
    }
}
