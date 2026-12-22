//! Drawing, in the manner of Claude Code itself: no boxes, thin rules, dim hints,
//! a `❯` pointer and one accent colour. Everything else is the terminal's own palette.

use super::{App, EFFORTS, InputAction, Mode, NewForm, STARTS};
use crate::fmt;
use cc_manager_core::{
    claude, config,
    sessions::Session,
    status::{self, Phase, Tone},
    usage::Meter,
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

fn meter(label: &str, meter: Option<Meter>, bar: bool) -> Vec<Span<'static>> {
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
    if let Some(reset) = meter.resets_at.filter(|r| *r > cc_manager_core::now()) {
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
    let mut count = match app.sessions.len() {
        _ if !app.loaded => String::new(),
        1 => "  1 session".into(),
        n => format!("  {n} sessions"),
    };
    let phases: Vec<Phase> = app.sessions.iter().map(Session::phase).collect();
    let working = phases.iter().filter(|p| p.working()).count();
    let waiting = phases.iter().filter(|p| p.needs_you()).count();
    if working > 0 {
        count.push_str(&format!(" · {working} working"));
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
    let mut spans = vec![Span::raw("   ")];
    spans.extend(meter("Session", usage.five_hour, true));
    spans.push(Span::raw("     "));
    spans.extend(meter("Week", usage.seven_day, true));
    for (name, m) in &usage.other {
        spans.push(Span::raw("     "));
        let label = name.trim_start_matches("seven_day_").replace('_', " ");
        spans.extend(meter(&label, Some(*m), false));
    }
    let top = Rect { height: 1, ..area };
    frame.render_widget(
        Paragraph::new(Line::styled(format!("{note} "), dim()).right_aligned()),
        top,
    );
    frame.render_widget(Paragraph::new(vec![title, Line::from(spans)]), area);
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
    let rows: Vec<Row> = app
        .sessions
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let selected = i == app.selected;
            let (glyph, style, word) = status(app, s);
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
            let changed = s
                .last_change()
                .map(|ms| fmt::ago((ms / 1000) as i64))
                .unwrap_or_default();
            let number = if i < 9 {
                format!("{}.", i + 1)
            } else {
                String::new()
            };
            let row = Row::new(vec![
                Cell::from(Span::styled(if selected { "❯" } else { "" }, pointer)),
                Cell::from(Span::styled(number, if selected { pointer } else { dim() })),
                Cell::from(Line::from(vec![
                    Span::styled(glyph, style),
                    Span::styled(format!(" {word}"), style),
                ])),
                Cell::from(Line::from(name)),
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
            ]);
            if selected { row.bold() } else { row }
        })
        .collect();
    // The status column is as wide as its longest text, within reason.
    let status_width = app
        .sessions
        .iter()
        .map(|s| status(app, s).2.chars().count() + 2)
        .max()
        .unwrap_or(0)
        .clamp(10, 34) as u16;
    let widths = [
        Constraint::Length(1),
        Constraint::Length(2),
        Constraint::Length(status_width),
        Constraint::Fill(3),
        Constraint::Length(12),
        Constraint::Length(12),
        Constraint::Length(6),
        Constraint::Length(7),
        Constraint::Length(7),
        Constraint::Fill(4),
        Constraint::Length(8),
        Constraint::Length(7),
    ];
    let table = Table::new(rows, widths)
        .header(Row::new(head).style(dim()))
        .column_spacing(1);
    let inner = Rect {
        x: area.x + 1,
        width: area.width.saturating_sub(2),
        ..area
    };
    frame.render_widget(table, inner);
    if app.loaded && app.sessions.is_empty() && area.height > 1 {
        let hint = Line::styled(
            "   No Claude Code session is running. Press n to start one.",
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
        parts.push(format!(
            "id {}",
            &live.session_id[..live.session_id.len().min(8)]
        ));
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
    let line = match &app.flash {
        Some((text, error, _)) => {
            let colour = if *error { Color::Red } else { Color::Green };
            Line::from(vec![Span::styled("  ● ", colour), Span::raw(text.clone())])
        }
        None if !app.lost.is_empty() => Line::styled(
            format!(
                "  ↺ {} sessions were open before the restart · b to bring them back · B to forget them",
                app.lost.len()
            ),
            Style::new().fg(accent(&app.cfg)),
        ),
        None => Line::styled(
            "  ? for shortcuts · enter to open · n new · x close · i send · g manager · b bring back after a restart · q quit",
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
    let detach = cc_manager_core::tmux::key_label(&app.cfg.detach_key).to_lowercase();
    let shell = cc_manager_core::tmux::key_label(&app.cfg.shell_key).to_lowercase();
    let prev = cc_manager_core::tmux::key_label(&app.cfg.prev_key).to_lowercase();
    let next = cc_manager_core::tmux::key_label(&app.cfg.next_key).to_lowercase();
    let keys: [(&str, &str); 20] = [
        ("enter, l, 1-9", "open the session"),
        ("j, k, arrows", "move"),
        ("n", "start a session"),
        ("x", "close the session; its conversation is kept"),
        ("i", "send a prompt without opening the session"),
        ("r", "rename the session"),
        ("g", "open the manager session, starting it if needed"),
        ("m", "make the session the manager, or stop it being one"),
        ("t", "take over a session from another terminal"),
        ("p", "show or hide the preview"),
        (
            "b, B",
            "bring back the sessions from before a restart, or forget them",
        ),
        ("u", "read the usage limits now"),
        ("R", "refresh the list"),
        ("q", "quit; the sessions keep running"),
        ("", ""),
        (&detach, "inside a session: back to the dashboard"),
        (
            &shell,
            "inside a session: a shell in its directory; again to close it",
        ),
        (&prev, "inside a session: the previous session"),
        (&next, "inside a session: the next session"),
        (
            "shift+pgup",
            "inside a session: scroll back; the mouse wheel works too",
        ),
    ];
    let inner = panel(frame, app, keys.len() as u16 + 2, "Shortcuts");
    let mut lines: Vec<Line> = keys
        .iter()
        .map(|(key, what)| {
            Line::from(vec![
                format!("   {key:<16}").bold(),
                Span::styled(*what, dim()),
            ])
        })
        .collect();
    lines.push(Line::from(""));
    lines.push(Line::styled(
        "   ★ manager · green ● finished since you last looked · any key to close",
        dim(),
    ));
    frame.render_widget(Paragraph::new(lines), inner);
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
    lines.push(choice(2, &form.models[form.model]));
    lines.push(choice(3, EFFORTS[form.effort]));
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
