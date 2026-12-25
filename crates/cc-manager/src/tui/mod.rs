//! The dashboard: state, input handling and the background readers.

mod ansi;
mod ui;

use anyhow::Result;
use cc_manager_core::{
    config::{self, Config, Place, State},
    keys::{self, Act},
    notify,
    ops::{self, Start, StartOptions},
    projects, recovery, role, service,
    sessions::{self, Host, Session, StatsCache},
    status,
    tmux::Tmux,
    usage::{self, Usage},
};
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::{
        event::{
            self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste,
            EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
            MouseEvent, MouseEventKind,
        },
        execute,
        terminal::{self, BeginSynchronizedUpdate, EndSynchronizedUpdate},
    },
    style::{Color, Modifier, Style},
    text::Line,
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

enum Msg {
    Sessions(Vec<Session>),
    Usage(Usage),
    Preview { key: String, text: String },
}

/// The pane whose screen the preview shows.
#[derive(Clone, PartialEq)]
struct PreviewTarget {
    key: String,
    tmux: Tmux,
    pane: String,
    /// The program failed: its output is in the scrollback.
    history: bool,
}

#[derive(Default)]
struct Shared {
    target: Mutex<Option<PreviewTarget>>,
    quit: AtomicBool,
    /// Set while a session is entered: nobody looks at the dashboard then.
    paused: AtomicBool,
    refresh: AtomicBool,
    refresh_usage: AtomicBool,
}

/// How often the sessions are noted while one of them has the terminal.
const NOTED_EVERY: Duration = Duration::from_secs(10);

fn session_worker(cfg: Config, shared: Arc<Shared>, tx: Sender<Msg>) {
    let mut stats = StatsCache::default();
    let interval = Duration::from_millis(cfg.refresh_ms.max(250));
    let mut last_full: Option<Instant> = None;
    let mut last_preview: Option<Instant> = None;
    let mut last_target: Option<PreviewTarget> = None;
    let mut last_noted = Instant::now();
    while !shared.quit.load(Relaxed) {
        if shared.paused.load(Relaxed) {
            // The sessions are noted all the same, for the case that they are lost
            // while one of them is on the screen.
            if last_noted.elapsed() >= NOTED_EVERY {
                recovery::look(&cfg);
                last_noted = Instant::now();
            }
            thread::sleep(Duration::from_millis(100));
            continue;
        }
        if shared.refresh.swap(false, Relaxed) || last_full.is_none_or(|t| t.elapsed() >= interval)
        {
            let mut list = recovery::look(&cfg);
            last_noted = Instant::now();
            stats.fill(&mut list);
            sessions::read_screens(&cfg, &mut list);
            // A name given while its session was busy is told to it now.
            ops::apply_names(&cfg, &list);
            if tx.send(Msg::Sessions(list)).is_err() {
                break;
            }
            last_full = Some(Instant::now());
        }
        let target = shared.target.lock().unwrap().clone();
        if target != last_target
            || last_preview.is_none_or(|t| t.elapsed() >= Duration::from_millis(500))
        {
            if let Some(t) = &target {
                let text = t.tmux.capture(&t.pane, true, t.history).unwrap_or_default();
                if tx
                    .send(Msg::Preview {
                        key: t.key.clone(),
                        text,
                    })
                    .is_err()
                {
                    break;
                }
            }
            last_target = target;
            last_preview = Some(Instant::now());
        }
        thread::sleep(Duration::from_millis(60));
    }
}

fn usage_worker(cfg: Config, shared: Arc<Shared>, tx: Sender<Msg>) {
    while !shared.quit.load(Relaxed) {
        if !shared.paused.load(Relaxed) {
            let force = shared.refresh_usage.swap(false, Relaxed);
            if tx.send(Msg::Usage(usage::current(&cfg, force))).is_err() {
                break;
            }
        }
        for _ in 0..50 {
            if shared.quit.load(Relaxed) || shared.refresh_usage.load(Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}

enum Action {
    Close(String),
    TakeOver(String),
    /// Open the session; needs the terminal, so `key` runs it.
    Open(String),
    /// Start the program of a failed session again.
    Restart(String),
    /// Start all sessions again that do not run and are remembered.
    Restore,
    Forget,
}

enum InputAction {
    Send(String),
    /// The same prompt to every marked session.
    SendMany(Vec<String>),
    Rename(String),
}

enum Mode {
    Normal,
    Help,
    Confirm {
        text: String,
        yes: bool,
        action: Action,
    },
    Input {
        title: String,
        buf: String,
        action: InputAction,
    },
    New(Box<NewForm>),
    /// Create the manager session, or change how it starts.
    Manager(Box<ManagerForm>),
    /// Typing the filter of the list.
    Filter,
    /// Choosing the model and the effort new sessions get.
    Defaults {
        field: usize,
        model: usize,
        effort: usize,
    },
    /// Choosing the answer to the question a session has open.
    Answer {
        key: String,
        question: status::Question,
        selected: usize,
    },
}

const STARTS: [&str; 3] = [
    "new conversation",
    "continue the latest",
    "pick a conversation",
];
const EFFORTS: [&str; 6] = ["default", "low", "medium", "high", "xhigh", "max"];
const FIELDS: usize = 6;

/// The form of the manager session.
#[derive(Debug, Clone)]
pub(super) struct ManagerForm {
    /// 0 name, 1 directory, 2 mode, 3 Remote Control, 4 service.
    pub field: usize,
    pub name: String,
    pub dir: String,
    /// 0 is the mode Claude Code is set to, then the modes in their order.
    pub mode: usize,
    pub remote: bool,
    pub service: bool,
    /// There is a manager already; the form changes it.
    pub exists: bool,
}

/// The new-session dialog.
struct NewForm {
    dir: String,
    candidates: Vec<PathBuf>,
    suggestions: Vec<PathBuf>,
    picked: Option<usize>,
    field: usize,
    start: usize,
    models: Vec<String>,
    model: usize,
    effort: usize,
    name: String,
    open: bool,
    /// The user chose how to start; else it follows the directory.
    touched: bool,
    /// When the directory's latest conversation was written, Unix seconds.
    saved: Option<i64>,
    /// The session that already runs in the directory.
    running: Option<(String, String)>,
}

impl NewForm {
    fn new(cfg: &Config) -> Self {
        let mut models = vec!["default".to_string()];
        models.extend(cfg.models.iter().cloned());
        let mut form = NewForm {
            dir: String::new(),
            candidates: projects::candidates(cfg),
            suggestions: Vec::new(),
            picked: None,
            field: 0,
            start: 0,
            models,
            model: 0,
            effort: 0,
            name: String::new(),
            open: true,
            touched: false,
            saved: None,
            running: None,
        };
        form.suggest();
        form
    }

    /// Look at the chosen directory: a directory with a conversation continues
    /// it, unless a session is on it already or the user chose otherwise.
    fn look(&mut self, sessions: &[Session]) {
        let dir = self.directory();
        self.saved = dir
            .as_deref()
            .and_then(projects::last_conversation)
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64);
        self.running = dir
            .as_deref()
            .and_then(|dir| sessions::running_in(sessions, dir))
            .map(|s| (s.key.clone(), s.name.clone()));
        if !self.touched {
            self.start = usize::from(self.saved.is_some() && self.running.is_none());
        }
    }

    fn suggest(&mut self) {
        let input = self.dir.trim();
        let mut out: Vec<PathBuf> = Vec::new();
        if input.starts_with(['/', '~', '.']) {
            let path = config::expand(input);
            let (parent, prefix) = if input.ends_with('/') {
                (path.clone(), String::new())
            } else {
                (
                    path.parent().unwrap_or(Path::new("/")).to_path_buf(),
                    path.file_name()
                        .map(|n| n.to_string_lossy().to_lowercase())
                        .unwrap_or_default(),
                )
            };
            if let Ok(entries) = fs::read_dir(&parent) {
                let mut children: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .filter(|p| {
                        let name = p
                            .file_name()
                            .map(|n| n.to_string_lossy().to_lowercase())
                            .unwrap_or_default();
                        name.starts_with(&prefix)
                            && (prefix.starts_with('.') || !name.starts_with('.'))
                    })
                    .collect();
                children.sort();
                out.extend(children);
            }
        }
        let lower = input.to_lowercase();
        let words: Vec<&str> = lower.split_whitespace().collect();
        for dir in &self.candidates {
            let text = config::tilde(&dir.to_string_lossy()).to_lowercase();
            if words.iter().all(|w| text.contains(w)) && !out.contains(dir) {
                out.push(dir.clone());
            }
        }
        out.truncate(200);
        self.suggestions = out;
        self.picked = None;
    }

    /// The directory the form currently points at.
    fn directory(&self) -> Option<PathBuf> {
        if let Some(i) = self.picked {
            return self.suggestions.get(i).cloned();
        }
        let typed = config::expand(self.dir.trim());
        if !self.dir.trim().is_empty() && typed.is_dir() {
            return Some(typed.canonicalize().unwrap_or(typed));
        }
        self.suggestions.first().cloned()
    }

    fn cycle(&mut self, forward: bool) {
        let step = |value: &mut usize, len: usize| {
            *value = if forward {
                (*value + 1) % len
            } else {
                (*value + len - 1) % len
            };
        };
        match self.field {
            1 => {
                step(&mut self.start, STARTS.len());
                self.touched = true;
            }
            2 => step(&mut self.model, self.models.len()),
            3 => step(&mut self.effort, EFFORTS.len()),
            5 => self.open = !self.open,
            _ => {}
        }
    }
}

/// How long a notice stays on the last line: a result is read at a glance, an
/// error needs the time to be read through.
const INFO_SHOWN: Duration = Duration::from_millis(2500);
const ERROR_SHOWN: Duration = Duration::from_secs(6);

struct App {
    cfg: Config,
    state: State,
    exe: PathBuf,
    shared: Arc<Shared>,
    sessions: Vec<Session>,
    loaded: bool,
    selected: usize,
    usage: Usage,
    preview: Option<(String, Vec<Line<'static>>)>,
    show_preview: bool,
    mode: Mode,
    flash: Option<(String, bool, Instant)>,
    last_status: HashMap<String, String>,
    /// Sessions that finished working since they were last looked at.
    attention: HashSet<String>,
    /// Session to move the selection to once it shows up in the list.
    pending_select: Option<String>,
    pruner: sessions::Pruner,
    /// Every session; `sessions` holds the ones the filter lets through.
    all: Vec<Session>,
    /// Words a session must contain to be listed.
    filter: String,
    /// Sessions marked to receive one prompt together.
    marks: HashSet<String>,
    /// Sessions the user closed here: their going is no news.
    closing: HashSet<String>,
    /// The keys of the dashboard and what they do.
    keymap: HashMap<String, Act>,
    /// Session to open again once the dialog on screen is done: the dialog was
    /// asked for from inside it.
    reopen: Option<String>,
    /// Start of the dashboard, the clock of the working animation.
    started: Instant,
    /// Screen row of the first session and how many are drawn, for the mouse.
    list_top: std::cell::Cell<u16>,
    list_rows: std::cell::Cell<u16>,
    quit: bool,
    /// The screen holds something else than the last frame of the dashboard, a
    /// session for one: the next frame is drawn whole.
    repaint: bool,
}

impl App {
    fn current(&self) -> Option<&Session> {
        self.sessions.get(self.selected)
    }

    fn info(&mut self, text: impl Into<String>) {
        self.flash = Some((text.into(), false, Instant::now()));
    }

    fn error(&mut self, text: impl ToString) {
        self.flash = Some((text.to_string(), true, Instant::now()));
    }

    fn set_sessions(&mut self, mut list: Vec<Session>) {
        // The commands and the keys of the bar change the saved state too.
        self.state = State::load();
        self.pruner.run(&list);
        // A session that went by itself is told once.
        let gone: Vec<String> = self
            .all
            .iter()
            .filter(|old| old.saved().is_none() && !list.iter().any(|s| s.key == old.key))
            .filter(|old| !self.closing.remove(&old.key))
            .map(|old| old.name.clone())
            .collect();
        if self.loaded && !gone.is_empty() {
            self.info(format!("{} ended", gone.join(", ")));
        }
        sessions::arrange(&mut list, &self.cfg, &self.state);
        let mut key = self.current().map(|s| s.key.clone());
        if let Some(wanted) = &self.pending_select
            && list.iter().any(|s| s.key == *wanted)
        {
            key = self.pending_select.take();
        }
        for session in &list {
            let status = session.status().to_string();
            let was_busy = self
                .last_status
                .get(&session.key)
                .is_some_and(|s| s == "busy");
            if was_busy && status != "busy" {
                self.attention.insert(session.key.clone());
            }
            self.last_status.insert(session.key.clone(), status);
        }
        self.last_status
            .retain(|k, _| list.iter().any(|s| s.key == *k));
        self.attention.retain(|k| list.iter().any(|s| s.key == *k));
        self.marks.retain(|k| list.iter().any(|s| s.key == *k));
        self.sessions = list.iter().filter(|s| self.passes(s)).cloned().collect();
        self.all = list;
        self.loaded = true;
        if let Some(i) = key.and_then(|k| self.sessions.iter().position(|s| s.key == k)) {
            self.selected = i;
        }
        self.select(self.selected as isize);
    }

    /// Whether the filter lets a session through: every word of it must be in
    /// the name, the directory, the state, the mode or the model.
    fn passes(&self, session: &Session) -> bool {
        let text = format!(
            "{} {} {} {} {} {}",
            session.name,
            session.own_name,
            session.cwd,
            session.phase().label(),
            session.mode().map(|m| m.label()).unwrap_or(""),
            session.stats.model.as_deref().unwrap_or(""),
        )
        .to_lowercase();
        self.filter
            .to_lowercase()
            .split_whitespace()
            .all(|word| text.contains(word))
    }

    /// Order, name and filter the sessions again after one of those changed.
    fn rearrange(&mut self) {
        let list = std::mem::take(&mut self.all);
        // Nothing went: the list is the same.
        let loaded = std::mem::replace(&mut self.loaded, false);
        self.set_sessions(list);
        self.loaded = loaded;
    }

    /// Select the next session that waits for an answer.
    fn next_waiting(&mut self) {
        let count = self.sessions.len();
        let found = (1..=count)
            .map(|step| (self.selected + step) % count)
            .find(|i| self.sessions[*i].phase().needs_you());
        match found {
            Some(index) => self.select(index as isize),
            None => self.info("no session needs you"),
        }
    }

    /// The models the defaults can be: Claude Code's own choice first.
    fn default_models(&self) -> Vec<String> {
        let mut models = vec![String::new()];
        models.extend(self.cfg.models.iter().cloned());
        // One set by hand in the configuration or with the command stays choosable.
        if let Some(model) = self
            .state
            .defaults(&self.cfg)
            .0
            .filter(|m| !models.contains(m))
        {
            models.push(model);
        }
        models
    }

    fn ask_defaults(&mut self) {
        let (model, effort) = self.state.defaults(&self.cfg);
        let at = |list: &[String], value: Option<String>| {
            list.iter()
                .position(|item| Some(item) == value.as_ref())
                .unwrap_or(0)
        };
        let efforts: Vec<String> = EFFORTS.iter().map(|e| e.to_string()).collect();
        self.mode = Mode::Defaults {
            field: 0,
            model: at(&self.default_models(), model),
            effort: at(&efforts, effort),
        };
    }

    fn save_defaults(&mut self, model: usize, effort: usize) {
        let model = self
            .default_models()
            .get(model)
            .cloned()
            .unwrap_or_default();
        // The first effort stands for Claude Code's own choice.
        let effort = match effort {
            0 => String::new(),
            n => EFFORTS.get(n).map(|e| e.to_string()).unwrap_or_default(),
        };
        let saved = State::update(|state| {
            state.default_model = Some(model.clone());
            state.default_effort = Some(effort.clone());
            state.clone()
        });
        let own = |value: &str| match value.is_empty() {
            true => "Claude Code's own".to_string(),
            false => value.to_string(),
        };
        match saved {
            Ok(state) => {
                self.state = state;
                self.info(format!(
                    "new sessions get model {} and effort {}",
                    own(&model),
                    own(&effort)
                ));
            }
            Err(e) => self.error(e),
        }
    }

    /// Read the question the selected session has open and offer its answers.
    fn ask_answer(&mut self) {
        let Some(session) = self.current() else {
            return;
        };
        if !session.phase().needs_you() {
            return self.info("this session does not wait for an answer");
        }
        let Some((tmux, _, pane)) = session.tmux(&self.cfg) else {
            return self.error("this session runs in another terminal");
        };
        let question = tmux
            .capture(pane, false, false)
            .ok()
            .and_then(|screen| status::read_question(&screen));
        match question {
            Some(question) => {
                self.mode = Mode::Answer {
                    key: session.key.clone(),
                    selected: question.choices.iter().position(|c| c.current).unwrap_or(0),
                    question,
                }
            }
            None => self.error("its question cannot be read here: open the session with enter"),
        }
    }

    /// Press keys in a session.
    fn press(&mut self, key: &str, keys: &[String], done: &str) {
        let Some(session) = self.all.iter().find(|s| s.key == key) else {
            return;
        };
        let Some((tmux, _, pane)) = session.tmux(&self.cfg) else {
            return self.error("this session runs in another terminal");
        };
        let mut args = vec!["send-keys", "-t", pane];
        args.extend(keys.iter().map(String::as_str));
        match tmux.run(args) {
            Ok(_) => self.info(format!("{done} {}", session.name)),
            Err(e) => self.error(e),
        }
        self.shared.refresh.store(true, Relaxed);
    }

    fn select(&mut self, index: isize) {
        let max = self.sessions.len().saturating_sub(1) as isize;
        self.selected = index.clamp(0, max) as usize;
        let target = self.current().and_then(|s| {
            let (tmux, _, pane) = s.tmux(&self.cfg)?;
            Some(PreviewTarget {
                key: s.key.clone(),
                tmux,
                pane: pane.to_string(),
                history: s.dead,
            })
        });
        *self.shared.target.lock().unwrap() = target;
    }

    /// Size a session gets when entered: the terminal minus the bar and its rule.
    fn session_size(&self) -> Option<(u16, u16)> {
        let (w, h) = terminal::size().ok()?;
        Some((w, h.saturating_sub(2 * self.cfg.status_bar as u16).max(2)))
    }

    /// Hand the terminal to tmux until the user comes back from the sessions.
    fn enter(&mut self, key: &str) {
        self.attention.remove(key);
        self.shared.paused.store(true, Relaxed);
        // The terminal stays on this screen with the dashboard on it: tmux draws the
        // session over it, and the dashboard later draws over the session. Leaving
        // the screen in between would show the shell under it for a frame.
        let _ = execute!(
            std::io::stdout(),
            DisableMouseCapture,
            DisableBracketedPaste
        );
        let result = ops::open(&self.cfg, &self.exe, key, false);
        if matches!(result, Ok((ops::Left::Quit, _))) {
            // Asked from inside a session: leave the manager, keep the sessions.
            self.quit = true;
            return;
        }
        let _ = execute!(std::io::stdout(), EnableBracketedPaste, EnableMouseCapture);
        self.repaint = true;
        self.shared.paused.store(false, Relaxed);
        self.shared.refresh.store(true, Relaxed);
        self.shared.refresh_usage.store(true, Relaxed);
        match result {
            Ok((left, last)) => {
                if left == ops::Left::Ended {
                    self.info("the session has ended");
                }
                if let ops::Left::Rename(tab) = &left {
                    self.set_sessions(recovery::look(&self.cfg));
                    self.ask_name(tab);
                    self.reopen = self.current_tmux_key(&last);
                }
                self.attention.remove(&last);
                if let Some(i) = self.sessions.iter().position(|s| s.key == last) {
                    self.select(i as isize);
                }
                self.pending_select = Some(last);
            }
            Err(e) => self.error(e),
        }
    }

    /// The key again when that session can be opened.
    fn current_tmux_key(&self, key: &str) -> Option<String> {
        let session = self.sessions.iter().find(|s| s.key == key)?;
        session.tmux(&self.cfg).map(|_| key.to_string())
    }

    /// Ask for the name of a tab. It is kept by the manager; Claude Code's own name
    /// for the session stays as it is.
    fn ask_name(&mut self, key: &str) {
        let Some(session) = self.sessions.iter().find(|s| s.key == key) else {
            return;
        };
        self.mode = Mode::Input {
            title: format!(
                "Name of the tab ({}) · empty for Claude's name",
                session.own_name
            ),
            buf: self.state.labels.get(key).cloned().unwrap_or_default(),
            action: InputAction::Rename(key.to_string()),
        };
    }

    fn rename(&mut self, key: &str, name: &str) {
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let Some(session) = self.all.iter().find(|s| s.key == key) else {
            return;
        };
        let done = ops::rename(&self.cfg, session, &name);
        self.state = State::load();
        match done {
            Ok(true) if name.is_empty() => self.info("the tab has Claude's name again"),
            Ok(true) => self.info(format!("named {name}")),
            Ok(false) => {}
            Err(e) => self.error(e),
        }
        self.set_sessions(recovery::look(&self.cfg));
    }

    /// Move the selected session among the tabs.
    fn move_current(&mut self, to: Place) {
        let Some(session) = self.current() else {
            return;
        };
        if session.is_manager(&self.cfg, &self.state) {
            return self.info("the manager stays first");
        }
        let key = session.key.clone();
        let shown = sessions::movable(&self.all, &self.cfg, &self.state);
        if let Err(e) = State::update(|state| state.place(&shown, &key, &to)) {
            return self.error(e);
        }
        self.rearrange();
    }

    /// The sessions that do not run and are remembered.
    fn stopped(&self) -> impl Iterator<Item = &Session> {
        self.all.iter().filter(|s| s.saved().is_some())
    }

    /// Start remembered sessions again: the ones with these ids, or all.
    fn bring_back(&mut self, ids: Option<&[String]>) -> Option<String> {
        let done = recovery::restore(&self.cfg, &self.exe, self.session_size(), ids);
        self.shared.refresh.store(true, Relaxed);
        match done {
            Ok(done) => {
                match done.failed.is_empty() {
                    true => self.info(done.summary()),
                    false => self.error(done.summary()),
                }
                let first = done.keys.into_iter().next();
                self.pending_select = first.clone();
                first
            }
            Err(e) => {
                self.error(e);
                None
            }
        }
    }

    fn enter_index(&mut self, index: usize) {
        let Some(session) = self.sessions.get(index) else {
            return;
        };
        self.selected = index;
        if let Some(id) = session.saved().map(str::to_string) {
            if let Some(key) = self.bring_back(Some(&[id])) {
                self.enter(&key);
            }
            return;
        }
        if session.tmux(&self.cfg).is_none() {
            self.error("this session runs in another terminal: press t to take it over");
            return;
        }
        let key = session.key.clone();
        // Nothing runs in a failed session: offer to start its program again. Its
        // last output is in the preview.
        if session.dead {
            let exit = session
                .exit
                .map(|c| format!(" (exit {c})"))
                .unwrap_or_default();
            self.mode = Mode::Confirm {
                text: format!(
                    "{} failed{exit}; its last output is in the preview. Start it again?",
                    session.name
                ),
                yes: true,
                action: Action::Restart(key),
            };
            return;
        }
        self.enter(&key);
    }

    /// The form that creates the manager session, or changes how it starts.
    fn ask_manager(&mut self) {
        let setup = self.state.manager(&self.cfg);
        let home = |path: &std::path::Path| match path.strip_prefix(config::expand("~")) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.to_string_lossy().into_owned(),
        };
        let form = match &setup {
            Some(setup) => ManagerForm {
                field: 0,
                name: setup.name.clone().unwrap_or_default(),
                dir: home(&setup.dir),
                mode: setup
                    .mode
                    .and_then(|mode| status::Mode::ALL.iter().position(|m| *m == mode))
                    .map_or(0, |at| at + 1),
                remote: setup.remote_control,
                service: service::status(&self.cfg).installed,
                exists: true,
            },
            None => ManagerForm {
                field: 0,
                name: "Manager".into(),
                dir: home(&ops::default_manager_dir()),
                mode: 0,
                remote: self.cfg.manager.remote_control,
                service: false,
                exists: false,
            },
        };
        self.mode = Mode::Manager(Box::new(form));
    }

    fn key_manager(&mut self, key: KeyEvent, mut form: Box<ManagerForm>) {
        const FIELDS: usize = 5;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let text = match form.field {
            0 => Some(&mut form.name),
            1 => Some(&mut form.dir),
            _ => None,
        };
        match (key.code, text) {
            (KeyCode::Esc, _) => return,
            (KeyCode::Char('c'), _) if ctrl => return,
            (KeyCode::Enter, _) => return self.save_manager(&form),
            (KeyCode::Char('u'), Some(text)) if ctrl => text.clear(),
            (KeyCode::Backspace, Some(text)) => drop(text.pop()),
            (KeyCode::Char(c), Some(text)) if !ctrl => text.push(c),
            (KeyCode::Tab | KeyCode::Down, _) => form.field = (form.field + 1) % FIELDS,
            (KeyCode::BackTab | KeyCode::Up, _) => form.field = (form.field + FIELDS - 1) % FIELDS,
            (KeyCode::Left | KeyCode::Right | KeyCode::Char(' '), None) => {
                let count = status::Mode::ALL.len() + 1;
                match form.field {
                    2 if key.code == KeyCode::Left => form.mode = (form.mode + count - 1) % count,
                    2 => form.mode = (form.mode + 1) % count,
                    3 => form.remote = !form.remote,
                    _ => form.service = !form.service,
                }
            }
            _ => {}
        }
        self.mode = Mode::Manager(form);
    }

    /// Set the manager session up as the form says, and its service; a manager that
    /// was created just now is started.
    fn save_manager(&mut self, form: &ManagerForm) {
        let change = ops::ManagerChange {
            dir: Some(config::expand(form.dir.trim())),
            name: Some(form.name.trim().to_string()),
            mode: Some(match form.mode {
                0 => String::new(),
                at => status::Mode::ALL[at - 1].label().to_string(),
            }),
            remote_control: Some(form.remote),
        };
        if form.dir.trim().is_empty() {
            self.mode = Mode::Manager(Box::new(form.clone()));
            return self.error("the manager session needs a directory");
        }
        if let Err(e) = ops::setup_manager(&self.cfg, &self.exe, &change) {
            self.mode = Mode::Manager(Box::new(form.clone()));
            return self.error(e);
        }
        self.state = State::load();
        let had = service::status(&self.cfg).installed;
        let done = match (form.service, had) {
            // It starts the session, now and at every login.
            (true, _) => service::install(&self.cfg, &self.exe),
            (false, true) => service::remove(&self.cfg),
            (false, false) => Ok(()),
        };
        if let Err(e) = done {
            return self.error(e);
        }
        self.shared.refresh.store(true, Relaxed);
        match (form.exists, form.service) {
            (true, _) => self.info("the manager session starts like this from now on"),
            (false, true) => self.info("the manager session is created; its service starts it"),
            (false, false) => self.enter_manager(),
        }
    }

    fn enter_manager(&mut self) {
        let found = self
            .sessions
            .iter()
            .position(|s| s.is_manager(&self.cfg, &self.state));
        if let Some(index) = found {
            return self.enter_index(index);
        }
        if self.state.manager(&self.cfg).is_none() {
            // There is none yet: ask how it shall be.
            return self.ask_manager();
        }
        match ops::start_manager(&self.cfg, &self.state, &self.exe, self.session_size()) {
            Ok(name) => self.enter(&format!("managed:{name}")),
            Err(e) => self.error(e),
        }
    }

    fn toggle_manager(&mut self) {
        let Some(session) = self.current() else {
            return;
        };
        let (name, cwd) = (session.name.clone(), session.cwd.clone());
        let id = session.live.as_ref().map(|l| l.session_id.clone());
        let before = self.state.manager_dir(&self.cfg);
        let was = session.is_manager(&self.cfg, &self.state);
        let saved = State::update(|state| {
            (state.manager_session_id, state.manager_cwd) = match was {
                true => (None, None),
                false => (id, Some(cwd)),
            };
            state.clone()
        });
        match saved {
            Ok(state) => self.state = state,
            Err(e) => return self.error(e),
        }
        if !was {
            self.info(format!("{name} is now the manager"));
        } else if self.cfg.manager.cwd.is_some() {
            self.info("manager reset to the one in the configuration file");
        } else {
            self.info(format!("{name} is no longer the manager"));
        }
        if let Err(e) = role::sync(&self.cfg, &self.exe, &self.state, before.as_deref()) {
            self.error(e);
        }
        self.rearrange();
    }

    fn run_action(&mut self, action: Action) {
        let key = match &action {
            Action::Open(key) => return self.enter(&key.clone()),
            Action::Close(key) | Action::TakeOver(key) | Action::Restart(key) => key.clone(),
            Action::Restore => {
                self.bring_back(None);
                return;
            }
            Action::Forget => {
                match recovery::forget(&self.cfg, None) {
                    Ok(1) => self.info("forgot 1 session"),
                    Ok(count) => self.info(format!("forgot {count} sessions")),
                    Err(e) => self.error(e),
                }
                self.shared.refresh.store(true, Relaxed);
                return;
            }
        };
        let Some(session) = self.sessions.iter().find(|s| s.key == key).cloned() else {
            return;
        };
        let result = match action {
            Action::Close(_) if session.saved().is_some() => {
                ops::close(&self.cfg, &session).map(|_| format!("forgot {}", session.name))
            }
            Action::Close(_) => {
                self.closing.insert(session.key.clone());
                ops::close(&self.cfg, &session).map(|_| format!("closed {}", session.name))
            }
            Action::TakeOver(_) => {
                self.closing.insert(session.key.clone());
                ops::take_over(&self.cfg, &self.exe, &session, self.session_size()).map(|name| {
                    self.pending_select = Some(format!("managed:{name}"));
                    format!("{} now runs here as {name}", session.name)
                })
            }
            Action::Restart(_) => {
                ops::restart(&self.cfg, &session).map(|_| format!("started {} again", session.name))
            }
            Action::Restore | Action::Forget | Action::Open(_) => return,
        };
        match result {
            Ok(text) => self.info(text),
            Err(e) => self.error(e),
        }
        self.shared.refresh.store(true, Relaxed);
    }

    fn run_input(&mut self, action: InputAction, text: String) {
        let keys = match action {
            InputAction::Send(key) => vec![key],
            InputAction::SendMany(keys) => keys,
            InputAction::Rename(key) => return self.rename(&key, &text),
        };
        if text.trim().is_empty() {
            return;
        }
        let (mut sent, mut failed) = (Vec::new(), Vec::new());
        for session in self.all.iter().filter(|s| keys.contains(&s.key)) {
            let Some((tmux, _, pane)) = session.tmux(&self.cfg) else {
                continue;
            };
            match tmux.send_text(pane, &text, true) {
                Ok(()) => sent.push(session.name.clone()),
                Err(e) => failed.push(format!("{}: {e}", session.name)),
            }
        }
        self.marks.clear();
        match failed.is_empty() {
            true => self.info(format!("sent to {}", sent.join(", "))),
            false => self.error(format!("not sent to {}", failed.join("; "))),
        }
        self.shared.refresh.store(true, Relaxed);
    }

    fn submit_new(&mut self, form: &NewForm) -> bool {
        let Some(cwd) = form.directory() else {
            self.error("no such directory");
            return false;
        };
        let choice = |list: &[String], i: usize| (i > 0).then(|| list[i].clone());
        let efforts: Vec<String> = EFFORTS.iter().map(|e| e.to_string()).collect();
        let mut start = [Start::New, Start::Continue, Start::Pick][form.start].clone();
        if start == Start::Continue {
            // Two sessions must not write the same conversation.
            if let Some((key, name)) = &form.running {
                self.mode = Mode::Confirm {
                    text: format!(
                        "{name} already runs in this directory, on its latest conversation. Open it?"
                    ),
                    yes: true,
                    action: Action::Open(key.clone()),
                };
                return true;
            }
            if form.saved.is_none() {
                start = Start::New;
            }
        }
        let options = StartOptions {
            cwd,
            name: Some(form.name.clone()).filter(|n| !n.trim().is_empty()),
            title: None,
            start,
            model: choice(&form.models, form.model),
            effort: choice(&efforts, form.effort),
            extra_args: Vec::new(),
            size: self.session_size(),
        };
        match ops::start(&self.cfg, &self.exe, &options) {
            Ok(name) => {
                self.info(format!("started {name}"));
                self.pending_select = Some(format!("managed:{name}"));
                self.shared.refresh.store(true, Relaxed);
                if form.open {
                    self.enter(&format!("managed:{name}"));
                }
                true
            }
            Err(e) => {
                self.error(e);
                false
            }
        }
    }

    fn key_normal(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // What no configuration changes: Ctrl+C, Esc, and a digit for a session.
        match key.code {
            KeyCode::Char('c') if ctrl => return self.quit = true,
            KeyCode::Esc if !self.marks.is_empty() => return self.marks.clear(),
            KeyCode::Esc if !self.filter.is_empty() => {
                self.filter.clear();
                return self.rearrange();
            }
            KeyCode::Esc => return,
            KeyCode::Char(c @ '1'..='9') if key.modifiers.is_empty() => {
                let index = c as usize - '1' as usize;
                // Only the ones that run have a number.
                if (self.sessions.get(index)).is_some_and(|s| s.saved().is_none()) {
                    self.enter_index(index);
                }
                return;
            }
            _ => {}
        }
        let Some(act) = key_name(&key).and_then(|name| self.keymap.get(&name).copied()) else {
            return;
        };
        let needs_it_running = match act {
            Act::Send => self.marks.is_empty(),
            Act::MoveDown
            | Act::MoveUp
            | Act::Name
            | Act::Mute
            | Act::Shell
            | Act::MakeManager
            | Act::TakeOver
            | Act::Mark
            | Act::Answer
            | Act::Decline => true,
            _ => false,
        };
        if needs_it_running && let Some(s) = self.current().filter(|s| s.saved().is_some()) {
            let text = format!("{} does not run · enter starts it again", s.name);
            return self.info(text);
        }
        match act {
            Act::Quit => self.quit = true,
            Act::MoveDown => self.move_current(Place::Right),
            Act::MoveUp => self.move_current(Place::Left),
            Act::Down => self.select(self.selected as isize + 1),
            Act::Up => self.select(self.selected as isize - 1),
            Act::Defaults => self.ask_defaults(),
            Act::Name => {
                if let Some(key) = self.current().map(|s| s.key.clone()) {
                    self.ask_name(&key);
                }
            }
            Act::Mute => {
                let Some(session) = self.current() else {
                    return;
                };
                let (key, name) = (session.key.clone(), session.name.clone());
                let muted = State::update(|state| match state.muted.remove(&key) {
                    true => false,
                    false => state.muted.insert(key.clone()),
                });
                match muted {
                    Ok(true) => self.info(format!("no notifications for {name}")),
                    Ok(false) => self.info(format!("notifications for {name} are on again")),
                    Err(e) => self.error(e),
                }
                self.state = State::load();
            }
            Act::Shell => {
                let Some(session) = self.current().cloned() else {
                    return;
                };
                match ops::show_shell(&self.cfg, &session) {
                    Ok(()) => self.enter(&session.key),
                    Err(e) => self.error(e),
                }
            }
            Act::First => self.select(0),
            Act::Last => self.select(isize::MAX),
            Act::Open => self.enter_index(self.selected),
            Act::New => {
                let mut form = Box::new(NewForm::new(&self.cfg));
                form.look(&self.sessions);
                self.mode = Mode::New(form);
            }
            Act::OpenManager => self.enter_manager(),
            Act::SetupManager => self.ask_manager(),
            Act::MakeManager => self.toggle_manager(),
            Act::Preview => self.show_preview = !self.show_preview,
            Act::Usage => {
                self.shared.refresh_usage.store(true, Relaxed);
                self.info("reading usage");
            }
            Act::Refresh => self.shared.refresh.store(true, Relaxed),
            Act::Help => self.mode = Mode::Help,
            Act::Restore | Act::Forget => {
                let restore = act == Act::Restore;
                // A session whose program has failed is started again too; it has its
                // tab, so it is closed and not forgotten.
                let failed =
                    (self.all.iter()).filter(|s| restore && s.dead && recovery::of(s).is_some());
                let names: Vec<&str> = (self.stopped().chain(failed))
                    .map(|s| s.name.as_str())
                    .collect();
                if names.is_empty() {
                    let text = match recovery::Record::load().open.len() {
                        1 => "1 session is remembered and runs".to_string(),
                        n => format!("{n} sessions are remembered and run"),
                    };
                    return self.info(text);
                }
                let sessions = match names.len() {
                    1 => "1 session".to_string(),
                    n => format!("{n} sessions"),
                };
                let names = names.join(", ");
                self.mode = Mode::Confirm {
                    text: match restore {
                        true => format!("Start {sessions} again? {names}"),
                        false => format!("Forget {sessions}? The conversations are kept. {names}"),
                    },
                    yes: restore,
                    action: if restore {
                        Action::Restore
                    } else {
                        Action::Forget
                    },
                };
            }
            Act::Close => {
                let Some(s) = self.current() else { return };
                let mut text = match s.saved() {
                    Some(_) => format!("Forget {}? Its conversation is kept.", s.name),
                    None => format!("Close {}?", s.name),
                };
                if s.status() == "busy" {
                    text.push_str(" It is working right now.");
                }
                if s.is_manager(&self.cfg, &self.state) {
                    text.push_str(" This is the manager session.");
                }
                if matches!(s.host, Host::Tmux { .. }) {
                    text.push_str(" It was not started here.");
                }
                match s.shells {
                    0 => {}
                    1 => text.push_str(" Its shell is closed with it."),
                    n => text.push_str(&format!(" Its {n} shells are closed with it.")),
                }
                self.mode = Mode::Confirm {
                    text,
                    yes: true,
                    action: Action::Close(s.key.clone()),
                };
            }
            Act::TakeOver => {
                let Some(s) = self.current() else { return };
                if matches!(s.host, Host::Managed { .. }) {
                    return self.info("already managed");
                }
                let mut text = format!(
                    "Take over {}? It is ended where it runs and resumed here.",
                    s.name
                );
                if s.status() == "busy" {
                    text.push_str(" It is working right now and will be interrupted.");
                }
                self.mode = Mode::Confirm {
                    text,
                    yes: true,
                    action: Action::TakeOver(s.key.clone()),
                };
            }
            Act::Send if !self.marks.is_empty() => {
                let marked: Vec<&Session> = self
                    .all
                    .iter()
                    .filter(|s| self.marks.contains(&s.key))
                    .collect();
                let names: Vec<&str> = marked.iter().map(|s| s.name.as_str()).collect();
                self.mode = Mode::Input {
                    title: format!("Send to {} sessions: {}", names.len(), names.join(", ")),
                    buf: String::new(),
                    action: InputAction::SendMany(marked.iter().map(|s| s.key.clone()).collect()),
                };
            }
            Act::Send => {
                let Some(s) = self.current() else { return };
                if s.tmux(&self.cfg).is_none() {
                    return self.error("this session runs in another terminal");
                }
                self.mode = Mode::Input {
                    title: format!("Send to {}", s.name),
                    buf: String::new(),
                    action: InputAction::Send(s.key.clone()),
                };
            }
            Act::Mark => {
                let Some(s) = self.current() else { return };
                if s.tmux(&self.cfg).is_none() {
                    return self.error("this session runs in another terminal");
                }
                let key = s.key.clone();
                if !self.marks.remove(&key) {
                    self.marks.insert(key);
                }
                self.select(self.selected as isize + 1);
            }
            Act::Filter => self.mode = Mode::Filter,
            Act::NeedsYou => self.next_waiting(),
            Act::Answer => self.ask_answer(),
            Act::Decline => {
                let Some(session) = self.current() else {
                    return;
                };
                if !session.phase().needs_you() {
                    return self.info("this session does not wait for an answer");
                }
                let key = session.key.clone();
                self.press(&key, &["Escape".to_string()], "declined in");
            }
        }
    }

    fn key_new(&mut self, key: KeyEvent, mut form: Box<NewForm>) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let text_field = matches!(form.field, 0 | 4);
        match key.code {
            KeyCode::Esc => return,
            KeyCode::Char('c') if ctrl => return,
            KeyCode::Enter => {
                if self.submit_new(&form) {
                    return;
                }
            }
            KeyCode::Tab => form.field = (form.field + 1) % FIELDS,
            KeyCode::BackTab => form.field = (form.field + FIELDS - 1) % FIELDS,
            KeyCode::Down if form.field == 0 && !form.suggestions.is_empty() => {
                let last = form.suggestions.len() - 1;
                form.picked = Some(form.picked.map_or(0, |i| (i + 1).min(last)));
            }
            KeyCode::Up if form.field == 0 => {
                form.picked = form.picked.and_then(|i| i.checked_sub(1));
            }
            KeyCode::Down => form.field = (form.field + 1) % FIELDS,
            KeyCode::Up => form.field = (form.field + FIELDS - 1) % FIELDS,
            // Take the suggestion into the field, to continue into its subdirectories.
            KeyCode::Right if form.field == 0 => {
                if let Some(dir) = form
                    .picked
                    .map_or(form.suggestions.first(), |i| form.suggestions.get(i))
                {
                    form.dir = format!("{}/", config::tilde(&dir.to_string_lossy()));
                    form.suggest();
                }
            }
            KeyCode::Left | KeyCode::Right => form.cycle(key.code == KeyCode::Right),
            KeyCode::Char(' ') if !text_field => form.cycle(true),
            KeyCode::Char('u') if ctrl && text_field => {
                if form.field == 0 {
                    form.dir.clear();
                    form.suggest();
                } else {
                    form.name.clear();
                }
            }
            KeyCode::Char('w') if ctrl && form.field == 0 => {
                let trimmed = form.dir.trim_end_matches('/');
                form.dir = trimmed
                    .rfind('/')
                    .map_or(String::new(), |i| trimmed[..=i].to_string());
                form.suggest();
            }
            KeyCode::Char(c) if !ctrl && form.field == 0 => {
                form.dir.push(c);
                form.suggest();
            }
            KeyCode::Backspace if form.field == 0 => {
                form.dir.pop();
                form.suggest();
            }
            KeyCode::Char(c) if !ctrl && form.field == 4 => form.name.push(c),
            KeyCode::Backspace if form.field == 4 => {
                form.name.pop();
            }
            _ => {}
        }
        form.look(&self.sessions);
        self.mode = Mode::New(form);
    }

    fn key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match std::mem::replace(&mut self.mode, Mode::Normal) {
            Mode::Normal => self.key_normal(key),
            Mode::Help => {}
            Mode::Confirm { text, yes, action } => match key.code {
                KeyCode::Char('y' | 'Y' | '1') => self.run_action(action),
                KeyCode::Enter if yes => self.run_action(action),
                KeyCode::Enter | KeyCode::Char('n' | 'N' | 'q' | '2') | KeyCode::Esc => {}
                KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::Char('j' | 'k') => {
                    self.mode = Mode::Confirm {
                        text,
                        yes: !yes,
                        action,
                    }
                }
                _ => self.mode = Mode::Confirm { text, yes, action },
            },
            Mode::Input {
                title,
                mut buf,
                action,
            } => match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    if key.code == KeyCode::Enter {
                        self.run_input(action, buf);
                    }
                    // Asked for from inside a session: back into it.
                    if let Some(key) = self.reopen.take() {
                        self.enter(&key);
                    }
                }
                KeyCode::Char('c') if ctrl => self.reopen = None,
                code => {
                    match code {
                        KeyCode::Char('u') if ctrl => buf.clear(),
                        KeyCode::Char(c) if !ctrl => buf.push(c),
                        KeyCode::Backspace => {
                            buf.pop();
                        }
                        _ => {}
                    }
                    self.mode = Mode::Input { title, buf, action };
                }
            },
            Mode::New(form) => self.key_new(key, form),
            Mode::Manager(form) => self.key_manager(key, form),
            Mode::Defaults {
                field,
                model,
                effort,
            } => {
                let models = self.default_models().len();
                let turn = |value: usize, count: usize, forward: bool| match forward {
                    true => (value + 1) % count,
                    false => (value + count - 1) % count,
                };
                let (mut field, mut model, mut effort) = (field, model, effort);
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Char('c') if ctrl => return,
                    KeyCode::Enter => return self.save_defaults(model, effort),
                    KeyCode::Up | KeyCode::Down | KeyCode::Tab | KeyCode::BackTab => {
                        field = 1 - field
                    }
                    KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') => {
                        let forward = key.code != KeyCode::Left;
                        match field {
                            0 => model = turn(model, models, forward),
                            _ => effort = turn(effort, EFFORTS.len(), forward),
                        }
                    }
                    _ => {}
                }
                self.mode = Mode::Defaults {
                    field,
                    model,
                    effort,
                };
            }
            Mode::Filter => {
                match key.code {
                    KeyCode::Enter => return,
                    KeyCode::Esc => self.filter.clear(),
                    KeyCode::Char('c') if ctrl => self.filter.clear(),
                    KeyCode::Char('u') if ctrl => self.filter.clear(),
                    KeyCode::Backspace if self.filter.is_empty() => return,
                    KeyCode::Backspace => drop(self.filter.pop()),
                    KeyCode::Char(c) if !ctrl => self.filter.push(c),
                    KeyCode::Up | KeyCode::Down => {
                        let step = if key.code == KeyCode::Up { -1 } else { 1 };
                        self.select(self.selected as isize + step);
                    }
                    _ => {}
                }
                let done =
                    matches!(key.code, KeyCode::Esc) || (ctrl && key.code == KeyCode::Char('c'));
                self.rearrange();
                if !done {
                    self.mode = Mode::Filter;
                }
            }
            Mode::Answer {
                key: session,
                question,
                selected,
            } => {
                let count = question.choices.len();
                let pick = match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Char('c') if ctrl => return,
                    KeyCode::Enter => Some(selected),
                    KeyCode::Char(c @ '1'..='9') => Some(c as usize - '1' as usize),
                    _ => None,
                };
                if let Some(choice) = pick.and_then(|i| question.choices.get(i)) {
                    return self.press(&session, &choice.keys, "answered");
                }
                let selected = match key.code {
                    KeyCode::Up | KeyCode::Char('k') => (selected + count - 1) % count,
                    KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => (selected + 1) % count,
                    _ => selected,
                };
                self.mode = Mode::Answer {
                    key: session,
                    question,
                    selected,
                };
            }
        }
    }

    /// The list follows the mouse: the wheel moves, a click selects, a click on the
    /// selected session opens it.
    fn mouse(&mut self, mouse: MouseEvent) {
        if !matches!(self.mode, Mode::Normal) {
            return;
        }
        match mouse.kind {
            MouseEventKind::ScrollDown => self.select(self.selected as isize + 1),
            MouseEventKind::ScrollUp => self.select(self.selected as isize - 1),
            MouseEventKind::Down(MouseButton::Left) => {
                let Some(index) = mouse.row.checked_sub(self.list_top.get()) else {
                    return;
                };
                let index = index as usize;
                if index >= self.list_rows.get() as usize || index >= self.sessions.len() {
                    return;
                }
                if index == self.selected {
                    self.enter_index(index);
                } else {
                    self.select(index as isize);
                }
            }
            _ => {}
        }
    }

    fn paste(&mut self, text: &str) {
        let text = text.replace(['\n', '\r'], " ");
        match &mut self.mode {
            Mode::Input { buf, .. } => buf.push_str(&text),
            Mode::Filter => {
                self.filter.push_str(text.trim());
                self.rearrange();
            }
            Mode::New(form) if form.field == 0 => {
                form.dir.push_str(text.trim());
                form.suggest();
            }
            Mode::New(form) if form.field == 4 => form.name.push_str(&text),
            _ => {}
        }
    }

    fn receive(&mut self, msg: Msg) {
        match msg {
            Msg::Sessions(list) => self.set_sessions(list),
            Msg::Usage(usage) => self.usage = usage,
            Msg::Preview { key, text } => self.preview = Some((key, ansi::parse(&text))),
        }
    }

    fn main_loop(&mut self, term: &mut DefaultTerminal, rx: &Receiver<Msg>) -> Result<()> {
        while !self.quit {
            while let Ok(msg) = rx.try_recv() {
                self.receive(msg);
            }
            if self
                .flash
                .as_ref()
                .is_some_and(|f| f.2.elapsed() > if f.1 { ERROR_SHOWN } else { INFO_SHOWN })
            {
                self.flash = None;
            }
            if std::mem::take(&mut self.repaint) {
                draw_whole(term, |frame| ui::draw(frame, self))?;
            } else {
                term.draw(|frame| ui::draw(frame, self))?;
            }
            if !event::poll(Duration::from_millis(100))? {
                continue;
            }
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => self.key(key),
                Event::Paste(text) => self.paste(&text),
                Event::Mouse(mouse) => self.mouse(mouse),
                _ => {}
            }
        }
        Ok(())
    }
}

/// A key as `[keys]` of the configuration writes it: `x`, `J`, `enter`,
/// `shift+up`, `ctrl+w`, `f5`. A capital letter says Shift by itself.
fn key_name(key: &KeyEvent) -> Option<String> {
    let name = match key.code {
        KeyCode::Char(' ') => "space".to_string(),
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Enter => "enter".into(),
        KeyCode::Tab | KeyCode::BackTab => "tab".into(),
        KeyCode::Up => "up".into(),
        KeyCode::Down => "down".into(),
        KeyCode::Left => "left".into(),
        KeyCode::Right => "right".into(),
        KeyCode::Home => "home".into(),
        KeyCode::End => "end".into(),
        KeyCode::PageUp => "pgup".into(),
        KeyCode::PageDown => "pgdn".into(),
        KeyCode::Delete => "del".into(),
        KeyCode::Insert => "ins".into(),
        KeyCode::Backspace => "backspace".into(),
        KeyCode::F(n) => format!("f{n}"),
        _ => return None,
    };
    let has = |modifier| key.modifiers.contains(modifier);
    let shift = match key.code {
        KeyCode::Char(_) => false,
        KeyCode::BackTab => true,
        _ => has(KeyModifiers::SHIFT),
    };
    let mut out = String::new();
    for (held, prefix) in [
        (has(KeyModifiers::CONTROL), "ctrl+"),
        (has(KeyModifiers::ALT), "alt+"),
        (shift, "shift+"),
    ] {
        if held {
            out.push_str(prefix);
        }
    }
    Some(out + &name)
}

fn enter_screen() -> DefaultTerminal {
    let mut term = ratatui::init();
    let _ = execute!(std::io::stdout(), EnableBracketedPaste, EnableMouseCapture);
    let _ = term.clear();
    term
}

/// Draw a frame over a screen that holds something else, a session that was open:
/// every cell is written, and the terminal shows the frame in one piece. The screen
/// is not cleared first, which would show for a moment.
fn draw_whole(term: &mut DefaultTerminal, draw: impl FnOnce(&mut Frame)) -> Result<()> {
    // Only cells that changed since the last frame are written. A last frame that
    // no cell of the dashboard is like makes that all of them.
    let never = Style::new()
        .fg(Color::Rgb(1, 2, 3))
        .bg(Color::Rgb(3, 2, 1))
        .add_modifier(Modifier::all());
    for cell in &mut term.current_buffer_mut().content {
        cell.set_symbol("\u{2593}").set_style(never);
    }
    term.swap_buffers();
    let mut out = std::io::stdout();
    let _ = execute!(out, BeginSynchronizedUpdate);
    let drawn = term.draw(draw).map(|_| ());
    let _ = execute!(out, EndSynchronizedUpdate);
    Ok(drawn?)
}

fn leave_screen() {
    let _ = execute!(
        std::io::stdout(),
        DisableMouseCapture,
        DisableBracketedPaste
    );
    ratatui::restore();
}

pub fn run(cfg: Config) -> Result<()> {
    let exe = std::env::current_exe()?;
    let tmux = Tmux::managed(&cfg);
    if tmux.running() {
        tmux.configure(&cfg, &exe)?;
    }
    notify::ensure_watcher(&cfg, &exe);
    // A mistake in `[keys]` is told before the screen is taken.
    let keymap: HashMap<String, Act> = keys::keymap(&cfg)?.into_iter().collect();
    let shared = Arc::new(Shared::default());
    let (tx, rx) = mpsc::channel();
    {
        let (cfg, shared, tx) = (cfg.clone(), shared.clone(), tx.clone());
        thread::spawn(move || session_worker(cfg, shared, tx));
    }
    {
        let (cfg, shared) = (cfg.clone(), shared.clone());
        thread::spawn(move || usage_worker(cfg, shared, tx));
    }
    let state = State::load();
    // A manager chosen with an older version gets its rights now.
    let granted = role::sync(&cfg, &exe, &state, None);
    let mut app = App {
        cfg,
        state,
        exe,
        shared: shared.clone(),
        sessions: Vec::new(),
        loaded: false,
        selected: 0,
        usage: Usage::default(),
        preview: None,
        show_preview: true,
        mode: Mode::Normal,
        flash: None,
        last_status: HashMap::new(),
        attention: HashSet::new(),
        pending_select: None,
        pruner: sessions::Pruner::default(),
        all: Vec::new(),
        filter: String::new(),
        marks: HashSet::new(),
        closing: HashSet::new(),
        keymap,
        reopen: None,
        started: Instant::now(),
        list_top: std::cell::Cell::new(0),
        list_rows: std::cell::Cell::new(0),
        quit: false,
        repaint: false,
    };
    if let Err(e) = granted {
        app.error(e);
    }
    let mut term = enter_screen();
    let result = app.main_loop(&mut term, &rx);
    leave_screen();
    shared.quit.store(true, Relaxed);
    // Quitting never ends a session: say so, and how to get back.
    let running = Tmux::managed(&app.cfg).session_names().len();
    if result.is_ok() && running > 0 {
        let plural = if running == 1 {
            "session keeps"
        } else {
            "sessions keep"
        };
        println!("cc-manager: {running} {plural} running. Run cc-manager again to return.");
    }
    result
}
