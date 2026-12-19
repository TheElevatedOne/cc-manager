//! Turns `tmux capture-pane -e` output (text with SGR colour sequences) into styled lines.

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

fn colour(codes: &[u16], i: &mut usize) -> Option<Color> {
    match codes.get(*i + 1) {
        Some(5) => {
            let c = codes.get(*i + 2).map(|n| Color::Indexed(*n as u8));
            *i += 2;
            c
        }
        Some(2) => {
            let rgb: Vec<u8> = codes
                .iter()
                .skip(*i + 2)
                .take(3)
                .map(|n| *n as u8)
                .collect();
            *i += 4;
            (rgb.len() == 3).then(|| Color::Rgb(rgb[0], rgb[1], rgb[2]))
        }
        _ => None,
    }
}

fn apply(style: &mut Style, params: &str) {
    // `38:2::r:g:b` and `38;2;r;g;b` both occur; empty parameters are dropped.
    let codes: Vec<u16> = if params.is_empty() {
        vec![0]
    } else {
        params
            .split([';', ':'])
            .filter_map(|p| p.parse().ok())
            .collect()
    };
    let mut i = 0;
    while i < codes.len() {
        match codes[i] {
            0 => *style = Style::default(),
            1 => *style = style.add_modifier(Modifier::BOLD),
            2 => *style = style.add_modifier(Modifier::DIM),
            3 => *style = style.add_modifier(Modifier::ITALIC),
            4 => *style = style.add_modifier(Modifier::UNDERLINED),
            7 => *style = style.add_modifier(Modifier::REVERSED),
            9 => *style = style.add_modifier(Modifier::CROSSED_OUT),
            22 => *style = style.remove_modifier(Modifier::BOLD | Modifier::DIM),
            23 => *style = style.remove_modifier(Modifier::ITALIC),
            24 => *style = style.remove_modifier(Modifier::UNDERLINED),
            27 => *style = style.remove_modifier(Modifier::REVERSED),
            29 => *style = style.remove_modifier(Modifier::CROSSED_OUT),
            n @ 30..=37 => style.fg = Some(Color::Indexed((n - 30) as u8)),
            38 => style.fg = colour(&codes, &mut i).or(style.fg),
            39 => style.fg = None,
            n @ 40..=47 => style.bg = Some(Color::Indexed((n - 40) as u8)),
            48 => style.bg = colour(&codes, &mut i).or(style.bg),
            49 => style.bg = None,
            58 => {
                colour(&codes, &mut i);
            }
            n @ 90..=97 => style.fg = Some(Color::Indexed((n - 90 + 8) as u8)),
            n @ 100..=107 => style.bg = Some(Color::Indexed((n - 100 + 8) as u8)),
            _ => {}
        }
        i += 1;
    }
}

pub fn parse(text: &str) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut style = Style::default();
    for raw in text.split('\n') {
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut buf = String::new();
        let mut chars = raw.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '\x1b' {
                if c != '\r' {
                    buf.push(c);
                }
                continue;
            }
            match chars.next() {
                Some('[') => {
                    let mut params = String::new();
                    let mut last = ' ';
                    for p in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&p) {
                            last = p;
                            break;
                        }
                        params.push(p);
                    }
                    if last == 'm' {
                        if !buf.is_empty() {
                            spans.push(Span::styled(std::mem::take(&mut buf), style));
                        }
                        apply(&mut style, &params);
                    }
                }
                // Operating system command (hyperlinks, titles): ends with BEL or ESC \.
                Some(']') => {
                    while let Some(p) = chars.next() {
                        if p == '\x07' {
                            break;
                        }
                        if p == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        if !buf.is_empty() {
            spans.push(Span::styled(buf, style));
        }
        lines.push(Line::from(spans));
    }
    while lines
        .last()
        .is_some_and(|l| l.spans.iter().all(|s| s.content.trim().is_empty()))
    {
        lines.pop();
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_attributes_become_styles() {
        let lines = parse(
            "plain \x1b[1;31mred\x1b[0m \x1b[38;5;208mx\x1b[38;2;1;2;3my\x1b[39m z\n\x1b[7mnext\x1b[m\n\n",
        );
        assert_eq!(lines.len(), 2);
        let spans = &lines[0].spans;
        assert_eq!(spans[0].content, "plain ");
        assert_eq!(spans[1].content, "red");
        assert_eq!(spans[1].style.fg, Some(Color::Indexed(1)));
        assert!(spans[1].style.add_modifier.contains(Modifier::BOLD));
        assert_eq!(spans[3].style.fg, Some(Color::Indexed(208)));
        assert_eq!(spans[4].style.fg, Some(Color::Rgb(1, 2, 3)));
        assert_eq!(spans[5].style.fg, None);
        assert!(
            lines[1].spans[0]
                .style
                .add_modifier
                .contains(Modifier::REVERSED)
        );
    }

    #[test]
    fn other_sequences_are_dropped() {
        let lines = parse("a\x1b]8;;http://x\x1b\\b\x1b]8;;\x07c\x1b[2Kd");
        let text: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(text, "abcd");
    }
}
