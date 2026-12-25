//! Drawing, in the manner of Claude Code itself: no boxes, thin rules, dim hints,
//! a `❯` pointer and one accent colour. Everything else is the terminal's own palette.

use super::{App, EFFORTS, InputAction, Mode, NewForm, STARTS};
use crate::fmt;
use cc_manager_core::{
    claude, config, keys,
    sessions::Session,
    status::{self, Phase, Tone},
    usage::{Meter, Usage},
};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style, Stylize},
    text::{Line, Span},
    widgets::{Cell, Clear, Paragraph, Row, Table, Wrap},
};

/// The glyphs Claude Code cycles through while it works.
const SPINNER: [&str; 6] = ["·", "✢", "✳", "✶", "✻", "✽"];

/// `#rrggbb` → colour; anything else falls back to the terminal's red.
pub fn accent(cfg: &config::Config) -> Color {
    let hex = cfg.accent.trim_start_matches('#');
    let part = |i: usize| {
        hex.get(i..i + 2)
            .and_then(|p| u8::from_str_radix(p, 16).ok())
    };
    match (hex.len(), part(0), part(2), part(4)) {
        (6, Some(r), Some(g), Some(b)) => Color::Rgb(r, g, b),
        _ => Color::LightRed,
    }
}

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

/// Glyph, its style and the word for a status.
fn status(app: &App, session: &Session) -> (String, Style, String) {
    let attention = app.attention.contains(&session.key);
    let phase = session.phase();
    let style = match phase.tone() {
        Tone::Accent => Style::new().fg(accent(&app.cfg)),
        Tone::Good if attention => Style::new().fg(Color::Green).bold(),
        Tone::Good | Tone::Quiet => dim(),
        Tone::Warn => Style::new().fg(Color::Yellow).bold(),
        Tone::Bad => Style::new().fg(Color::Red),
        Tone::Shell => Style::new().fg(Color::Magenta),
    };
    let glyph = match phase {
        Phase::Working => {
            let frame = (app.started.elapsed().as_millis() / 140) as usize % SPINNER.len();
            SPINNER[frame]
        }
        _ => phase.glyph(),
    };
    let label = match phase {
        // Finished while nobody looked.
        Phase::Idle if attention => "done".to_string(),
        _ => phase.label(),
    };
    (glyph.into(), style, label)
}

fn level_colour(percent: f64) -> Color {
    match percent {
        p if p >= 90.0 => Color::Red,
        p if p >= 75.0 => Color::Yellow,
        _ => Color::Green,
    }
}

fn meter(label: &str, meter: Option<Meter>, bar: bool, reset: bool) -> Vec<Span<'static>> {
    let Some(meter) = meter else {
        return vec![Span::styled(format!("{label} n/a"), dim())];
    };
    let percent = meter.current();
    let colour = level_colour(percent);
    let mut spans = vec![Span::styled(format!("{label} "), dim())];
    if bar {
        let filled = ((percent / 10.0).round() as usize).min(10);
        spans.push(Span::styled("█".repeat(filled), colour));
        spans.push(Span::styled("░".repeat(10 - filled), dim()));
        spans.push(Span::raw(" "));
    }
    spans.push(Span::styled(
        format!("{percent:.0}%"),
        Style::new().fg(colour).bold(),
    ));
    let resets_at = meter.resets_at.filter(|_| reset);
    if let Some(reset) = resets_at.filter(|r| *r > cc_manager_core::now()) {
        spans.push(Span::styled(
            format!(" · resets {}", fmt::reset(reset)),
            dim(),
        ));
    }
    spans
}

/// A horizontal rule over the whole width, optionally with a title set into it.
fn rule(frame: &mut Frame, area: Rect, title: Option<&str>, style: Style) {
    let width = area.width as usize;
    let line = match title {
        Some(title) => {
            let used = 4 + title.chars().count();
            Line::from(vec![
                Span::styled("── ", style),
                Span::styled(title.to_string(), Style::new().bold()),
                Span::styled(
                    format!(" {}", "─".repeat(width.saturating_sub(used))),
                    style,
                ),
            ])
        }
        None => Line::styled("─".repeat(width), style),
    };
    frame.render_widget(Paragraph::new(line), area);
}

fn header(frame: &mut Frame, area: Rect, app: &App) {
    let usage = &app.usage;
    let note = match (&usage.error, usage.read_at) {
        (_, 0) => usage
            .error
            .clone()
            .unwrap_or_else(|| "reading usage".into()),
        (Some(e), at) => {
            let short: String = e.chars().take(40).collect();
            format!("{} · {} · {short}", usage.source, fmt::since(at))
        }
        (None, at) => format!("{} · {}", usage.source, fmt::since(at)),
    };
    let phases: Vec<Phase> = app.all.iter().map(Session::phase).collect();
    let stopped = phases.iter().filter(|p| **p == Phase::Stopped).count();
    let mut count = match phases.len() - stopped {
        _ if !app.loaded => String::new(),
        1 => "  1 session".into(),
        n => format!("  {n} sessions"),
    };
    let working = phases.iter().filter(|p| p.working()).count();
    let waiting = phases.iter().filter(|p| p.needs_you()).count();
    if working > 0 {
        count.push_str(&format!(" · {working} working"));
    }
    if stopped > 0 {
        count.push_str(&format!(" · {stopped} not running"));
    }
    let needs = match waiting {
        0 => String::new(),
        1 => " · 1 needs you".into(),
        n => format!(" · {n} need you"),
    };
    let title = Line::from(vec![
        Span::styled(" ✻ CC Manager", Style::new().fg(accent(&app.cfg)).bold()),
        Span::styled(concat!(" ", env!("CARGO_PKG_VERSION")), dim()),
        Span::styled(count, dim()),
        Span::styled(needs, Style::new().fg(Color::Yellow).bold()),
    ]);
    let top = Rect { height: 1, ..area };
    frame.render_widget(
        Paragraph::new(Line::styled(format!("{note} "), dim()).right_aligned()),
        top,
    );
    let limits = usage_line(usage, area.width as usize);
    frame.render_widget(Paragraph::new(vec![title, limits]), area);
}

/// Session, week and the limits the plan has for single models (the Fable models,
/// for one), with as much of bars and reset times as the width has room for.
pub(super) fn usage_line(usage: &Usage, width: usize) -> Line<'static> {
    // Label, meter, and whether its reset time is worth saying.
    let mut meters = vec![
        ("Session".to_string(), usage.five_hour, true),
        ("Week".to_string(), usage.seven_day, true),
    ];
    for scoped in &usage.scoped {
        // A model's limit is counted over the window of the plan's: the time that
        // window resets is said once.
        let (label, whole) = match scoped.group.as_str() {
            "session" => (format!("{} 5h", scoped.name), usage.five_hour),
            _ => (scoped.name.clone(), usage.seven_day),
        };
        let own = whole.is_none_or(|whole| whole.resets_at != scoped.meter.resets_at);
        meters.push((label, Some(scoped.meter), own));
    }
    // Bars of session and week, bars of the others, reset times.
    let tiers = [
        (true, true, true),
        (true, false, true),
        (false, false, true),
        (false, false, false),
    ];
    let draw = |(main, others, resets): (bool, bool, bool)| {
        let mut spans = vec![Span::raw("   ")];
        for (i, (label, m, own)) in meters.iter().enumerate() {
            if i > 0 {
                spans.push(Span::raw(if resets { "     " } else { "   " }));
            }
            let bar = if i < 2 { main } else { others };
            spans.extend(meter(label, *m, bar, resets && *own));
        }
        Line::from(spans)
    };
    tiers
        .into_iter()
        .map(draw)
        .find(|line| line.width() <= width)
        .unwrap_or_else(|| draw((false, false, false)))
}

/// The columns of a row that are shown.
fn shown<T>(columns: Vec<T>, show: &[bool; 12]) -> Vec<T> {
    columns
        .into_iter()
        .zip(show)
        .filter_map(|(column, on)| on.then_some(column))
        .collect()
}

fn table(frame: &mut Frame, area: Rect, app: &App) {
    app.list_top.set(area.y + 1);
    app.list_rows.set(area.height.saturating_sub(1));
    let head = [
        "",
        "",
        "Status",
        "Name",
        "Mode",
        "Model",
        "Effort",
        "Context",
        "Tokens",
        "Directory",
        "Host",
        "Changed",
    ];
    let pointer = Style::new().fg(accent(&app.cfg)).bold();
    let names: Vec<Line> = app
        .sessions
        .iter()
        .map(|s| {
            let mut name = vec![Span::raw(s.name.clone())];
            if s.is_manager(&app.cfg, &app.state) {
                name.push(Span::styled(" ★", Style::new().fg(accent(&app.cfg))));
            }
            match s.shells {
                0 => {}
                1 => name.push(Span::styled(" · shell", dim())),
                n => name.push(Span::styled(format!(" · {n} shells"), dim())),
            }
            if app.state.muted.contains(&s.key) {
                name.push(Span::styled(" · muted", dim()));
            }
            Line::from(name)
        })
        .collect();
    // The status and the name are as wide as their longest text, within reason; the
    // directory has what is left. Where that is too little, a session that waits
    // shows only what it waits for (its mark and colour already say that it does),
    // and after that the columns a narrow terminal can do without are left out.
    let word = |s: &Session, short: bool| match (short, s.phase()) {
        (true, Phase::NeedsYou(what)) => what,
        _ => status(app, s).2,
    };
    let status_want = |short: bool| {
        let longest = app.sessions.iter().map(|s| word(s, short).chars().count());
        (longest.max().unwrap_or(0) + 2).clamp(10, 34) as u16
    };
    let name_want = names
        .iter()
        .map(Line::width)
        .max()
        .unwrap_or(0)
        .clamp(10, 44) as u16;
    // Pointer, number, status, name, mode, model, effort, context, tokens, directory,
    // host, changed. A width of 0 is worked out below.
    const WIDTHS: [u16; 12] = [1, 2, 0, 0, 12, 12, 6, 7, 7, 0, 8, 7];
    const DIRECTORY: usize = 9;
    // Given up in this order: host, changed, tokens, effort, context, model.
    const SPARE: [usize; 6] = [10, 11, 8, 6, 7, 5];
    let mut show = [true; 12];
    // What the status, the name and the directory have between them.
    let room = |show: &[bool; 12]| {
        let shown = show.iter().filter(|on| **on).count() as u16;
        let fixed: u16 = (0..12).filter(|i| show[*i]).map(|i| WIDTHS[i]).sum();
        area.width
            .saturating_sub(2 + fixed + shown.saturating_sub(1))
    };
    let short = status_want(false) + name_want + 14 > room(&show);
    let status_width = status_want(short);
    let enough = status_width + name_want.min(26);
    if enough > room(&show) {
        show[DIRECTORY] = false;
        for column in SPARE {
            if enough <= room(&show) {
                break;
            }
            show[column] = false;
        }
    }
    let name_width = name_want.min(room(&show).saturating_sub(status_width).max(10));
    let rows: Vec<Row> = app
        .sessions
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let selected = i == app.selected;
            let (glyph, style, _) = status(app, s);
            let word = word(s, short);
            let changed = s
                .last_change()
                .map(|ms| fmt::ago((ms / 1000) as i64))
                .unwrap_or_default();
            let marked = app.marks.contains(&s.key);
            let number = if marked {
                "✓".to_string()
            } else if i < 9 && s.saved().is_none() {
                format!("{}.", i + 1)
            } else {
                String::new()
            };
            let cells = vec![
                Cell::from(Span::styled(if selected { "❯" } else { "" }, pointer)),
                Cell::from(Span::styled(
                    number,
                    if selected || marked { pointer } else { dim() },
                )),
                Cell::from(Line::from(vec![
                    Span::styled(glyph, style),
                    Span::styled(format!(" {word}"), style),
                ])),
                Cell::from(names[i].clone()),
                Cell::from(match s.mode() {
                    // Plan mode stands out: nothing is changed while it is on.
                    Some(mode @ status::Mode::Plan) => Span::styled(
                        format!("{} {}", mode.glyph(), mode.label()),
                        Style::new().fg(Color::Cyan).bold(),
                    ),
                    Some(mode) => Span::styled(mode.label(), dim()),
                    None => Span::raw(""),
                }),
                Cell::from(
                    s.stats
                        .model
                        .as_deref()
                        .map(claude::model_name)
                        .unwrap_or_default(),
                ),
                Cell::from(s.stats.effort.clone().unwrap_or_default()),
                Cell::from(fmt::tokens(s.stats.context)),
                Cell::from(fmt::tokens(s.stats.total())),
                Cell::from(Span::styled(config::tilde(&s.cwd), dim())),
                Cell::from(Span::styled(s.host_label(), dim())),
                Cell::from(Span::styled(changed, dim())),
            ];
            let row = Row::new(shown(cells, &show));
            match (selected, s.saved()) {
                (true, _) => row.bold(),
                (false, Some(_)) => row.style(dim()),
                (false, None) => row,
            }
        })
        .collect();
    let widths: Vec<Constraint> = (0..12)
        .map(|column| match column {
            2 => Constraint::Length(status_width),
            3 => Constraint::Length(name_width),
            DIRECTORY => Constraint::Fill(1),
            other => Constraint::Length(WIDTHS[other]),
        })
        .collect();
    let table = Table::new(rows, shown(widths, &show))
        .header(Row::new(shown(head.to_vec(), &show)).style(dim()))
        .column_spacing(1);
    let inner = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(2),
        ..area
    };
    frame.render_widget(table, inner);
    if app.loaded && app.sessions.is_empty() && area.height > 1 {
        let hint = Line::styled(
            match app.all.is_empty() {
                true => "   No Claude Code session is running. Press n to start one.",
                false => "   No session matches the filter. Esc shows all.",
            },
            dim(),
        );
        frame.render_widget(
            Paragraph::new(hint),
            Rect {
                y: area.y + 1,
                height: 1,
                ..area
            },
        );
    }
}

fn details(session: &Session) -> Vec<Line<'static>> {
    let stats = &session.stats;
    let mut parts: Vec<String> = Vec::new();
    if session.own_name != session.name {
        parts.push(format!("claude calls it {}", session.own_name));
    }
    if let Some(live) = &session.live {
        parts.push(format!("pid {}", live.pid));
        if let Some(version) = &live.version {
            parts.push(format!("claude {version}"));
        }
    }
    if let Some((id, _)) = session.conversation() {
        parts.push(format!("id {}", id.get(..8).unwrap_or(id)));
    }
    if let (Some(_), Some(ms)) = (session.saved(), session.last_change()) {
        parts.push(format!("ran until {}", fmt::since((ms / 1000) as i64)));
    }
    if let Some(live) = &session.live {
        parts.push(format!(
            "started {}",
            fmt::since((live.started_at / 1000) as i64)
        ));
    }
    if let Some(tmux) = session.tmux_session() {
        parts.push(format!("tmux {tmux}"));
    }
    if stats.responses > 0 {
        parts.push(format!(
            "in {} · out {} · cache write {} · cache read {}",
            fmt::tokens(stats.input),
            fmt::tokens(stats.output),
            fmt::tokens(stats.cache_write),
            fmt::tokens(stats.cache_read)
        ));
        if stats.subagents > 0 {
            parts.push(format!("subagents {}", fmt::tokens(stats.subagents)));
        }
        parts.push(format!("{} responses", stats.responses));
    }
    let mut lines = vec![Line::styled(format!("    ⎿  {}", parts.join(" · ")), dim())];
    if let Some(prompt) = &stats.last_prompt {
        lines.push(Line::styled(format!("       last prompt: {prompt}"), dim()));
    }
    lines
}

fn preview(frame: &mut Frame, area: Rect, app: &App) {
    let Some(session) = app.current() else { return };
    let height = area.height as usize;
    let lines: Vec<Line> = match &app.preview {
        _ if session.saved().is_some() => vec![
            Line::from(""),
            Line::styled(
                "  ⎿  This session does not run. It was not closed: a crash, a restart or a power cut ended it.",
                dim(),
            ),
            Line::styled(
                "     Enter starts it again on its conversation · x forgets it, the conversation is kept.",
                dim(),
            ),
        ],
        _ if session.tmux_session().is_none() => vec![
            Line::from(""),
            Line::styled(
                "  ⎿  This session runs in another terminal, so its screen cannot be shown.",
                dim(),
            ),
            Line::styled(
                "     Press t to take it over: it is ended there and resumed here.",
                dim(),
            ),
        ],
        Some((key, lines)) if *key == session.key => {
            lines[lines.len().saturating_sub(height)..].to_vec()
        }
        _ => Vec::new(),
    };
    frame.render_widget(Paragraph::new(lines), area);
}

fn footer(frame: &mut Frame, area: Rect, app: &App) {
    let colour = Style::new().fg(accent(&app.cfg));
    let shown = format!("{} of {}", app.sessions.len(), app.all.len());
    let line = match &app.flash {
        _ if matches!(app.mode, Mode::Filter) => {
            let text = format!("  / {}", app.filter);
            frame.set_cursor_position((area.x + Line::from(text.as_str()).width() as u16, area.y));
            Line::from(vec![
                Span::styled(text, colour),
                Span::styled(
                    format!("     {shown} · enter keeps the filter · esc shows all"),
                    dim(),
                ),
            ])
        }
        Some((text, error, _)) => {
            let colour = if *error { Color::Red } else { Color::Green };
            Line::from(vec![Span::styled("  ● ", colour), Span::raw(text.clone())])
        }
        None if !app.marks.is_empty() => Line::styled(
            format!(
                "  ✓ {} marked · i sends one prompt to them · esc takes the marks off",
                app.marks.len()
            ),
            colour,
        ),
        None if !app.filter.is_empty() => Line::styled(
            format!(
                "  / {} · {shown} · / to change it · esc shows all",
                app.filter
            ),
            colour,
        ),
        None if app.stopped().next().is_some() => Line::styled(
            match app.stopped().count() {
                1 => "  ↺ 1 session does not run · b starts it again · B forgets it".to_string(),
                n => format!(
                    "  ↺ {n} sessions do not run · b starts all of them again · B forgets all · enter and x do it for one"
                ),
            },
            colour,
        ),
        None => Line::styled(
            "  ? keys · enter open · n new · x close · i send · r name · a needs you · y answer · / filter · q quit",
            dim(),
        ),
    };
    frame.render_widget(Paragraph::new(line), area);
}

/// A dialog in Claude Code's manner: it takes the bottom of the screen, under an
/// accent rule, with its title on the first line. Returns the area for its content.
fn panel(frame: &mut Frame, app: &App, height: u16, title: &str) -> Rect {
    let area = frame.area();
    let height = (height + 2).min(area.height);
    let rect = Rect {
        y: area.bottom() - height,
        height,
        ..area
    };
    frame.render_widget(Clear, rect);
    let colour = Style::new().fg(accent(&app.cfg));
    rule(frame, Rect { height: 1, ..rect }, None, colour);
    let title = Line::styled(format!(" {title}"), colour.bold());
    frame.render_widget(
        Paragraph::new(title),
        Rect {
            y: rect.y + 1,
            height: 1,
            ..rect
        },
    );
    Rect {
        y: rect.y + 2,
        height: height - 2,
        ..rect
    }
}

fn option(text: &str, selected: bool, colour: Color) -> Line<'static> {
    if selected {
        Line::styled(format!(" ❯ {text}"), Style::new().fg(colour).bold())
    } else {
        Line::from(format!("   {text}"))
    }
}

fn help(frame: &mut Frame, app: &App) {
    let (left, right) = (keys::dashboard(&app.cfg), keys::session(&app.cfg));
    let rows = left.len().max(right.len()) as u16;
    let inner = panel(frame, app, rows + 3, "Keys");
    let [first, second] =
        Layout::horizontal([Constraint::Percentage(54), Constraint::Percentage(46)]).areas(inner);
    let column = |title: &str, entries: &[keys::Entry]| {
        let mut lines = vec![Line::styled(format!("   {title}"), dim().bold())];
        lines.extend(entries.iter().map(|e| {
            Line::from(vec![
                format!("   {:<25}", e.keys).bold(),
                Span::styled(e.what.clone(), dim()),
            ])
        }));
        Paragraph::new(lines)
    };
    frame.render_widget(column("In the dashboard", &left), first);
    frame.render_widget(column("Inside a session", &right), second);
    let legend = Line::styled(
        "   ★ manager · ◆ needs you · green ● finished since you last looked · [keys] in the configuration changes the left column · any key to close",
        dim(),
    );
    frame.render_widget(
        Paragraph::new(legend),
        Rect {
            y: inner.bottom().saturating_sub(1),
            height: 1,
            ..inner
        },
    );
}

fn new_form(frame: &mut Frame, app: &App, form: &NewForm) {
    let colour = accent(&app.cfg);
    let most = (frame.area().height.saturating_sub(16) as usize).clamp(3, 8);
    let shown = form.suggestions.len().clamp(1, most);
    let inner = panel(frame, app, shown as u16 + 8, "New session");
    let label = |i: usize, text: &str| {
        if form.field == i {
            Span::styled(format!(" ❯ {text:<11}"), Style::new().fg(colour).bold())
        } else {
            Span::raw(format!("   {text:<11}"))
        }
    };
    let choice = |i: usize, text: &str| {
        let name = ["", "Start", "Model", "Effort", "", "Open"][i];
        Line::from(vec![
            label(i, name),
            Span::styled("‹ ", dim()),
            Span::raw(text.to_string()),
            Span::styled(" ›", dim()),
        ])
    };
    let mut lines = vec![Line::from(vec![
        label(0, "Directory"),
        Span::raw(form.dir.clone()),
    ])];
    let first = form.picked.map_or(0, |p| p.saturating_sub(shown - 1));
    for row in 0..shown {
        let index = first + row;
        lines.push(match form.suggestions.get(index) {
            Some(dir) => {
                let text = config::tilde(&dir.to_string_lossy());
                if form.picked == Some(index) {
                    Line::styled(
                        format!("            ❯ {text}"),
                        Style::new().fg(colour).bold(),
                    )
                } else if form.picked.is_none()
                    && index == 0
                    && form.directory().as_ref() == Some(dir)
                {
                    Line::from(format!("              {text}"))
                } else {
                    Line::styled(format!("              {text}"), dim())
                }
            }
            None => Line::from(""),
        });
    }
    let mut start = choice(1, STARTS[form.start]);
    // Why it starts this way.
    let why = match (form.start, &form.running, form.saved) {
        (0, Some((_, name)), _) => format!("{name} already runs in this directory"),
        (0, None, None) => "nothing is saved for this directory yet".to_string(),
        (0, None, Some(_)) => "the saved conversation is left alone".to_string(),
        (1, Some((_, name)), _) => format!("{name} is on it: Enter offers to open that session"),
        (1, None, Some(at)) => format!("last used {}", fmt::since(at)),
        (1, None, None) => "nothing is saved here: a new conversation starts".to_string(),
        _ => String::new(),
    };
    start.push_span(Span::styled(format!("  {why}"), dim()));
    lines.push(start);
    let (default_model, default_effort) = app.state.defaults(&app.cfg);
    // What "default" comes to: the manager's own, see the Defaults form.
    let with_default = |i: usize, text: &str, chosen: usize, default: Option<String>| {
        let mut line = choice(i, text);
        if chosen == 0 {
            let what = default.unwrap_or_else(|| "Claude Code's own".into());
            line.push_span(Span::styled(format!("  {what}"), dim()));
        }
        line
    };
    lines.push(with_default(
        2,
        &form.models[form.model],
        form.model,
        default_model,
    ));
    lines.push(with_default(
        3,
        EFFORTS[form.effort],
        form.effort,
        default_effort,
    ));
    lines.push(Line::from(vec![
        label(4, "Name"),
        Span::raw(form.name.clone()),
    ]));
    lines.push(choice(
        5,
        if form.open {
            "after starting"
        } else {
            "no, stay here"
        },
    ));
    lines.push(Line::from(""));
    lines.push(Line::styled(
        "   Enter to start · Tab for the next field · ←→ to change · ↑↓ to pick · → to go into · Esc to cancel",
        dim(),
    ));
    frame.render_widget(Paragraph::new(lines), inner);
    let (text, row) = match form.field {
        0 => (&form.dir, 0),
        4 => (&form.name, shown as u16 + 4),
        _ => return,
    };
    let x = inner.x + 14 + Line::from(text.as_str()).width() as u16;
    frame.set_cursor_position((x.min(inner.right().saturating_sub(1)), inner.y + row));
}

pub fn draw(frame: &mut Frame, app: &App) {
    let [top, line, body, bottom_rule, bottom] = Layout::vertical([
        Constraint::Length(2),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    header(frame, top, app);
    rule(frame, line, None, dim());
    rule(frame, bottom_rule, None, dim());
    footer(frame, bottom, app);
    if app.show_preview && body.height >= 12 {
        let rows = (app.sessions.len() as u16 + 1).clamp(2, (body.height / 2).max(2));
        let [list, info, title, screen] = Layout::vertical([
            Constraint::Length(rows),
            Constraint::Length(2),
            Constraint::Length(1),
            Constraint::Min(2),
        ])
        .areas(body);
        table(frame, list, app);
        if let Some(session) = app.current() {
            frame.render_widget(Paragraph::new(details(session)), info);
        }
        rule(frame, title, app.current().map(|s| s.name.as_str()), dim());
        preview(frame, screen, app);
    } else {
        table(frame, body, app);
    }
    let colour = accent(&app.cfg);
    match &app.mode {
        Mode::Normal => {}
        Mode::Help => help(frame, app),
        Mode::New(form) => new_form(frame, app, form),
        Mode::Confirm { text, yes, .. } => {
            let inner = panel(frame, app, 6, "Confirm");
            let lines = vec![
                Line::from(format!(" {text}")),
                Line::from(""),
                option("1. Yes", *yes, colour),
                option("2. No", !*yes, colour),
                Line::from(""),
                Line::styled("   Enter to confirm · Esc to cancel", dim()),
            ];
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        Mode::Filter => {}
        Mode::Manager(form) => {
            let title = match form.exists {
                true => "The manager session",
                false => "Create the manager session",
            };
            let inner = panel(frame, app, 10, title);
            let label = |i: usize, name: &str| match form.field == i {
                true => Span::styled(format!(" ❯ {name:<15}"), Style::new().fg(colour).bold()),
                false => Span::raw(format!("   {name:<15}")),
            };
            let text = |i: usize, name: &str, value: &str| {
                let mut spans = vec![label(i, name), Span::raw(value.to_string())];
                if form.field == i {
                    spans.push(Span::styled("▏", Style::new().fg(colour)));
                }
                Line::from(spans)
            };
            let choice = |i: usize, name: &str, value: &str, note: &str| {
                Line::from(vec![
                    label(i, name),
                    Span::styled("‹ ", dim()),
                    Span::raw(value.to_string()),
                    Span::styled(" ›", dim()),
                    Span::styled(format!("  {note}"), dim()),
                ])
            };
            let on_off = |on: bool| if on { "on" } else { "off" };
            let mode = match form.mode {
                0 => "Claude Code's own",
                at => status::Mode::ALL[at - 1].label(),
            };
            let lines = vec![
                text(0, "Name", &form.name),
                text(1, "Directory", &form.dir),
                choice(
                    2,
                    "Mode",
                    mode,
                    if mode == "bypass" {
                        "it asks for no permission at all"
                    } else {
                        ""
                    },
                ),
                choice(
                    3,
                    "Remote Control",
                    on_off(form.remote),
                    "reach it from the Claude apps",
                ),
                choice(
                    4,
                    "Start at login",
                    on_off(form.service),
                    &format!(
                        "a {}; it also brings the session back",
                        cc_manager_core::service::kind()
                    ),
                ),
                Line::from(""),
                Line::styled(
                    "   The session you tell to open, check and close the others. It may run cc-manager",
                    dim(),
                ),
                Line::styled("   without asking and knows how.", dim()),
                Line::from(""),
                Line::styled(
                    match form.exists {
                        true => "   ↑/↓ field · ←/→ change · Enter to save · Esc to cancel",
                        false => "   ↑/↓ field · ←/→ change · Enter to create · Esc to cancel",
                    },
                    dim(),
                ),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        Mode::Defaults {
            field,
            model,
            effort,
        } => {
            let inner = panel(frame, app, 6, "Model and effort of new sessions");
            let own = |text: &str| match text.is_empty() || text == "default" {
                true => "Claude Code's own".to_string(),
                false => text.to_string(),
            };
            let row = |i: usize, name: &str, value: String| {
                let label = match *field == i {
                    true => Span::styled(format!(" ❯ {name:<8}"), Style::new().fg(colour).bold()),
                    false => Span::raw(format!("   {name:<8}")),
                };
                Line::from(vec![
                    label,
                    Span::styled("‹ ", dim()),
                    Span::raw(value),
                    Span::styled(" ›", dim()),
                ])
            };
            let models = app.default_models();
            let lines = vec![
                row(
                    0,
                    "Model",
                    own(models.get(*model).map_or("", String::as_str)),
                ),
                row(
                    1,
                    "Effort",
                    own(EFFORTS.get(*effort).copied().unwrap_or("")),
                ),
                Line::from(""),
                Line::styled(
                    "   Every session started here gets these, whatever /model in another session saved.",
                    dim(),
                ),
                Line::from(""),
                Line::styled("   ←/→ to change · Enter to save · Esc to cancel", dim()),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        Mode::Answer {
            key,
            question,
            selected,
        } => {
            let name = app
                .all
                .iter()
                .find(|s| s.key == *key)
                .map_or("", |s| s.name.as_str());
            let height = (question.context.len() + question.choices.len()) as u16 + 5;
            let inner = panel(frame, app, height, &format!("Answer {name}"));
            let mut lines: Vec<Line> = question
                .context
                .iter()
                .map(|line| Line::styled(format!(" {line}"), dim()))
                .collect();
            lines.push(Line::from(""));
            lines.push(Line::from(format!(" {}", question.title)).bold());
            for (i, choice) in question.choices.iter().enumerate() {
                lines.push(option(
                    &format!("{}. {}", i + 1, choice.text),
                    i == *selected,
                    colour,
                ));
            }
            lines.push(Line::from(""));
            lines.push(Line::styled(
                "   Enter or its number to answer · Esc to leave it open",
                dim(),
            ));
            frame.render_widget(Paragraph::new(lines), inner);
        }
        Mode::Input { title, buf, action } => {
            let inner = panel(frame, app, 3, title);
            let width = inner.width.saturating_sub(5) as usize;
            let chars: Vec<char> = buf.chars().collect();
            let tail: String = chars[chars.len().saturating_sub(width)..].iter().collect();
            let lines = vec![
                Line::from(vec![
                    Span::styled(" ❯ ", Style::new().fg(colour).bold()),
                    Span::raw(tail.clone()),
                ]),
                Line::styled("─".repeat(inner.width as usize), dim()),
                Line::styled(
                    match action {
                        InputAction::Rename(_) => "   Enter to save · Esc to cancel",
                        _ => "   Enter to send · Esc to cancel",
                    },
                    dim(),
                ),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
            let x = inner.x + 3 + Line::from(tail.as_str()).width() as u16;
            frame.set_cursor_position((x.min(inner.right().saturating_sub(1)), inner.y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_manager_core::usage::Scoped;

    fn text(line: &Line) -> String {
        line.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    #[test]
    fn the_limit_of_a_model_stands_beside_session_and_week() {
        let later = cc_manager_core::now() + 3 * 86400;
        let week = Meter {
            percent: 32.0,
            resets_at: Some(later),
        };
        let mut usage = Usage {
            five_hour: Some(Meter {
                percent: 39.0,
                resets_at: Some(cc_manager_core::now() + 3600),
            }),
            seven_day: Some(week),
            ..Usage::default()
        };
        // A plan without such a limit: session and week, as before.
        let plain = text(&usage_line(&usage, 200));
        assert!(plain.contains("Session") && plain.contains("Week") && !plain.contains("Fable"));
        usage.scoped.push(Scoped {
            key: "fable".into(),
            name: "Fable".into(),
            group: "weekly".into(),
            meter: Meter {
                percent: 63.0,
                resets_at: Some(later),
            },
        });
        // Wide: three bars; the week's reset time is said once.
        let wide = text(&usage_line(&usage, 200));
        assert!(wide.contains("Fable ██████░░░░ 63%"), "{wide}");
        assert_eq!(wide.matches("resets").count(), 2, "{wide}");
        // A limit with a window of its own says when that resets.
        usage.scoped[0].meter.resets_at = Some(later + 86400);
        assert_eq!(text(&usage_line(&usage, 200)).matches("resets").count(), 3);
        usage.scoped[0].meter.resets_at = Some(later);
        // Narrower: the bars go, the model's first, then the reset times.
        let lines: Vec<String> = [100, 80, 60, 40]
            .into_iter()
            .map(|width| {
                let line = usage_line(&usage, width);
                assert!(line.width() <= width, "{width}: {}", line.width());
                text(&line)
            })
            .collect();
        assert!(lines[0].contains("Week ███") && lines[0].contains("Fable 63%"));
        assert!(!lines[1].contains('█') && lines[1].contains("resets"));
        assert!(!lines[2].contains("resets") && lines[2].contains("Fable 63%"));
        assert_eq!(lines[2], lines[3]);
    }
}
