//! CC Manager: one terminal for all Claude Code sessions.

mod fmt;
mod tui;

use anyhow::{Result, bail};
use cc_manager_core::{
    bar, claude,
    config::{self, Config, Place, State},
    keys, notify,
    ops::{self, Start, StartOptions},
    projects, recovery, role,
    sessions::{self, Session, StatsCache},
    status::{Mode, Phase, Tone},
    tmux::Tmux,
    usage::{self, Meter},
};
use clap::{CommandFactory, Parser, Subcommand};
use serde_json::json;
use std::process::ExitCode;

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
    /// Show the manager session, or make a session the manager
    Manager {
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
    /// Start the sessions again that were open when the computer went down
    Restore {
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
    },
    /// Print a shell completion script
    Completions { shell: clap_complete::Shell },
}

fn load_sessions(cfg: &Config, with_stats: bool) -> Vec<Session> {
    let mut list = sessions::discover(cfg);
    recovery::observe(cfg, &State::load(), &list);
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
    Ok(())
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
        None => sessions::find(list, session),
    }
}

fn attach(cfg: &Config, key: &str) -> Result<()> {
    let (left, _) = ops::open(cfg, &std::env::current_exe()?, key)?;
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

/// tmux style markup colouring a percentage by how close the limit is.
fn tmux_meter(label: &str, meter: Option<Meter>) -> Option<String> {
    let percent = meter?.current();
    let colour = match percent {
        p if p >= 90.0 => "red",
        p if p >= 75.0 => "yellow",
        _ => "green",
    };
    Some(format!(
        "#[dim]{label} #[nodim fg={colour}]{percent:.0}%#[default]"
    ))
}

fn usage_command(cfg: &Config, as_json: bool, refresh: bool, tmux: bool) -> Result<()> {
    let usage = usage::current(cfg, refresh);
    if tmux {
        print!("{}", usage_meters(cfg));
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
    sessions::arrange(&mut list, cfg, &State::load());
    list.retain(|s| s.tmux(cfg).is_some());
    let here = |s: &Session| match &s.host {
        sessions::Host::Managed { session, .. } => real(&own) == wanted && session == current,
        sessions::Host::Tmux {
            socket, session, ..
        } => real(socket) == wanted && session == current,
        sessions::Host::External => false,
    };
    let accent = cfg.tmux_accent();
    let tabs: Vec<bar::Tab> = list
        .iter()
        .map(|session| {
            let phase = session.phase();
            let colour = match phase.tone() {
                Tone::Accent => format!("fg={accent}"),
                Tone::Good => "fg=green".to_string(),
                Tone::Warn => "fg=yellow bold".to_string(),
                Tone::Bad => "fg=red".to_string(),
                Tone::Quiet => "dim".to_string(),
                Tone::Shell => "fg=magenta".to_string(),
            };
            // Plan mode shows on the tab, as Claude Code marks it itself.
            let plan = session.mode() == Some(Mode::Plan);
            bar::Tab {
                name: session.name.clone(),
                glyph: match plan {
                    true => format!("#[fg=cyan]⏸ #[default]#[{colour}]{}", phase.glyph()),
                    false => format!("#[{colour}]{}", phase.glyph()),
                },
                glyph_width: if plan { 3 } else { 1 },
                current: here(session),
                needs_you: phase.needs_you(),
            }
        })
        .collect();
    // With the width of the terminal known, the usage figures come from here too
    // and keep their place at the right end however many tabs there are.
    let usage = match width {
        Some(_) => usage_meters(cfg),
        None => String::new(),
    };
    let room = width.map_or(0, |w| w.saturating_sub(bar::drawn_width(&usage) + 2));
    print!("{}", bar::layout(&tabs, room, &accent));
    if !usage.is_empty() {
        print!("#[align=right]{usage} ");
    }
}

/// The usage of the account as the bar shows it.
fn usage_meters(cfg: &Config) -> String {
    let usage = usage::current(cfg, false);
    let mut meters = vec![
        tmux_meter("session", usage.five_hour),
        tmux_meter("week", usage.seven_day),
    ];
    // The limits of single models, when the plan has them: `fable 63%`.
    for scoped in &usage.scoped {
        let label = scoped.name.to_lowercase().replace('#', "");
        meters.push(tmux_meter(&label, Some(scoped.meter)));
    }
    let meters: Vec<String> = meters.into_iter().flatten().collect();
    meters.join("#[dim] · #[default]")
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
        Cmd::Restore { list, forget } => {
            let lost = recovery::observe(&cfg, &State::load(), &sessions::discover(&cfg));
            if lost.is_empty() {
                println!("no sessions from before a restart");
            } else if list {
                for session in lost {
                    println!(
                        "{}\t{}\t{}",
                        session.title(),
                        session.cwd,
                        session.session_id
                    );
                }
            } else if forget {
                println!("forgot {} sessions", recovery::forget()?);
            } else {
                let done = recovery::restore(&cfg, &exe, None)?;
                println!("{}", done.summary());
                for name in done.started {
                    println!("{name}");
                }
            }
            Ok(())
        }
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
            let key = found.key.clone();
            State::update(|state| match name.is_empty() {
                true => drop(state.labels.remove(&key)),
                false => drop(state.labels.insert(key, name.clone())),
            })?;
            match name.is_empty() {
                true => println!("{} has its own name again", found.own_name),
                false => println!("{} is now shown as {name}", found.own_name),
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
        Cmd::Manager { session, clear } => {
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
                    None => println!("no manager session"),
                },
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
        } => {
            status_line(&cfg, socket.as_deref(), &current, width.filter(|w| *w > 0));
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
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cc-manager: {error:#}");
            ExitCode::FAILURE
        }
    }
}
