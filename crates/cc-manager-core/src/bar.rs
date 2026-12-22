//! The tabs of the bar inside a session, fitted to the room the terminal has.
//!
//! With few sessions every tab shows its whole name. As the row fills up, the
//! names are cut shorter; when even short names do not fit, the row shows the
//! tabs around the current one and says how many are out of sight on each side.
//! The usage figures at the right end of the bar always keep their place.

use unicode_width::UnicodeWidthStr;

/// One session of the bar.
#[derive(Debug, Clone)]
pub struct Tab {
    pub name: String,
    /// The mark of its state, with its tmux style, and how wide it draws.
    pub glyph: String,
    pub glyph_width: usize,
    pub current: bool,
    pub needs_you: bool,
}

/// The name at the left end; a click on it is the dashboard.
const HEAD: &str = " ✻ CC Manager ";
/// What is left of it when the tabs need the room.
const SHORT_HEAD: &str = " ✻ ";
/// Name lengths tried in turn before tabs are left out.
const CAPS: [usize; 6] = [usize::MAX, 30, 24, 20, 16, 13];
/// Name length when only a part of the tabs is shown.
const WINDOW_CAP: usize = 16;
/// Room kept for a "‹12" at an end where tabs are out of sight.
const MARKER: usize = 5;

/// `name` cut to `cap` columns, with an ellipsis when something is left out.
fn clip(name: &str, cap: usize) -> String {
    if name.width() <= cap {
        return name.to_string();
    }
    let mut out = String::new();
    for c in name.chars() {
        if out.width() + c.to_string().width() + 1 > cap {
            break;
        }
        out.push(c);
    }
    format!("{}…", out.trim_end())
}

fn tab_width(tab: &Tab, cap: usize) -> usize {
    // Pointer or indent, mark, space, name, space, gap.
    2 + tab.glyph_width + 1 + clip(&tab.name, cap).width() + 1 + 2
}

fn draw(tab: &Tab, number: usize, cap: usize, accent: &str) -> String {
    let name = clip(&tab.name, cap).replace('#', "");
    let glyph = &tab.glyph;
    let body = if tab.current {
        format!("#[fg={accent} bold]❯ #[default]{glyph}#[default bold] {name}#[default] ")
    } else if tab.needs_you {
        // It waits for the user: the tab stands out among the others.
        format!("  {glyph}#[default fg=yellow bold] {name}#[default] ")
    } else {
        format!("  {glyph}#[default dim] {name}#[default] ")
    };
    // Each tab is a mouse range that carries its number.
    format!("#[range=user|{number}]{body}#[norange]  ")
}

/// The left part of the bar in `room` columns; `room` 0 means any width.
pub fn layout(tabs: &[Tab], room: usize, accent: &str) -> String {
    let head = |text: &str| {
        format!("#[range=user|dashboard]#[fg={accent} bold]{text}#[default]#[norange] ")
    };
    let whole = match room {
        0 => usize::MAX,
        room => room,
    };
    let all = |cap: usize| tabs.iter().map(|t| tab_width(t, cap)).sum::<usize>();
    let with_name = whole.saturating_sub(HEAD.width() + 1);
    if let Some(cap) = CAPS.into_iter().find(|cap| all(*cap) <= with_name) {
        let mut out = head(HEAD);
        for (i, tab) in tabs.iter().enumerate() {
            out.push_str(&draw(tab, i + 1, cap, accent));
        }
        return out;
    }
    if tabs.is_empty() {
        return head(HEAD);
    }
    // Not all fit: the name gives its room to the tabs.
    let mut out = head(SHORT_HEAD);
    let room = whole.saturating_sub(SHORT_HEAD.width() + 1);
    // The current tab and as many of its neighbours as there is room for.
    let widths: Vec<usize> = tabs.iter().map(|t| tab_width(t, WINDOW_CAP)).collect();
    let current = tabs.iter().position(|t| t.current).unwrap_or(0);
    let last = tabs.len() - 1;
    let markers = |lo: usize, hi: usize| MARKER * (usize::from(lo > 0) + usize::from(hi < last));
    let (mut lo, mut hi, mut used) = (current, current, widths[current]);
    loop {
        let mut grown = false;
        if hi < last && used + widths[hi + 1] + markers(lo, hi + 1) <= room {
            hi += 1;
            used += widths[hi];
            grown = true;
        }
        if lo > 0 && used + widths[lo - 1] + markers(lo - 1, hi) <= room {
            lo -= 1;
            used += widths[lo];
            grown = true;
        }
        if !grown {
            break;
        }
    }
    // The number of tabs out of sight; a click on it opens the nearest of them.
    let marker = |hidden: &[Tab], number: usize, text: String| {
        let style = match hidden.iter().any(|t| t.needs_you) {
            true => "fg=yellow bold",
            false => "dim",
        };
        format!("#[range=user|{number}]#[{style}]{text}#[default]#[norange]")
    };
    if lo > 0 {
        out.push_str(&marker(&tabs[..lo], lo, format!("‹{lo} ")));
    }
    let cap = match used + markers(lo, hi) > room {
        // On a very narrow terminal even the current tab is cut to what there is.
        true => room
            .saturating_sub(markers(lo, hi) + 6 + tabs[current].glyph_width)
            .max(2),
        // The room no further tab fits into goes to the names of the tabs shown.
        false => (WINDOW_CAP..=CAPS[1])
            .rev()
            .find(|cap| {
                let shown: usize = tabs[lo..=hi].iter().map(|t| tab_width(t, *cap)).sum();
                shown + markers(lo, hi) <= room
            })
            .unwrap_or(WINDOW_CAP),
    };
    for (i, tab) in tabs.iter().enumerate().take(hi + 1).skip(lo) {
        out.push_str(&draw(tab, i + 1, cap, accent));
    }
    if hi < last {
        out.push_str(&marker(&tabs[hi + 1..], hi + 2, format!("{}›", last - hi)));
    }
    out
}

/// How wide a text with tmux styles (`#[...]`) draws.
pub fn drawn_width(text: &str) -> usize {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("#[") {
        plain.push_str(&rest[..start]);
        rest = match rest[start..].find(']') {
            Some(end) => &rest[start + end + 1..],
            None => "",
        };
    }
    plain.push_str(rest);
    plain.width()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tabs(names: &[&str], current: usize) -> Vec<Tab> {
        names
            .iter()
            .enumerate()
            .map(|(i, name)| Tab {
                name: name.to_string(),
                glyph: "#[fg=green]●".into(),
                glyph_width: 1,
                current: i == current,
                needs_you: false,
            })
            .collect()
    }

    #[test]
    fn everything_shows_when_there_is_room() {
        let list = tabs(&["Bulwark Rust rewrite", "Elebar", "oss-focus"], 1);
        let bar = layout(&list, 120, "red");
        assert!(bar.contains("Bulwark Rust rewrite") && bar.contains("oss-focus"));
        assert!(!bar.contains('‹') && !bar.contains('›'));
        assert!(drawn_width(&bar) <= 120);
        // No width given: nothing is cut.
        assert_eq!(layout(&list, 0, "red"), bar);
    }

    #[test]
    fn names_are_cut_before_tabs_are_left_out() {
        let list = tabs(
            &[
                "Bulwark Rust rewrite of everything",
                "clean-up of the whole workdir",
                "Elebar",
            ],
            2,
        );
        let bar = layout(&list, 70, "red");
        assert!(bar.contains('…') && bar.contains("Elebar"));
        assert!(!bar.contains('›') && !bar.contains('‹'));
        assert!(drawn_width(&bar) <= 70, "{}", drawn_width(&bar));
        for number in 1..=3 {
            assert!(bar.contains(&format!("range=user|{number}]")));
        }
    }

    #[test]
    fn a_full_bar_shows_the_tabs_around_the_current_one() {
        let names: Vec<String> = (1..=12).map(|i| format!("session {i}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        for current in [0, 5, 11] {
            let mut list = tabs(&names, current);
            list[0].needs_you = true;
            let bar = layout(&list, 90, "red");
            assert!(drawn_width(&bar) <= 90, "{current}: {}", drawn_width(&bar));
            assert!(bar.contains(&format!(" session {}#", current + 1)));
            assert_eq!(bar.contains('‹'), current > 0, "{current}");
            assert_eq!(bar.contains('›'), current < 11, "{current}");
            // The tab that waits is out of sight on the left: its marker says so.
            if current == 11 {
                assert!(bar.contains("#[fg=yellow bold]‹"));
            }
        }
        // Room that no further tab fits into is used for longer names.
        let long: Vec<String> = (1..=9)
            .map(|i| format!("a session with a long name {i}"))
            .collect();
        let long: Vec<&str> = long.iter().map(String::as_str).collect();
        let bar = layout(&tabs(&long, 4), 100, "red");
        assert!(drawn_width(&bar) <= 100, "{}", drawn_width(&bar));
        // Three tabs fit; cut to 16 columns they would leave 17 unused.
        assert_eq!(bar.matches("a session with a lon…").count(), 3, "{bar}");
        // Very narrow: still within the room, still the current tab.
        let bar = layout(&tabs(&names, 5), 34, "red");
        assert!(drawn_width(&bar) <= 34, "{}", drawn_width(&bar));
        assert!(bar.contains("range=user|6]"));
    }

    #[test]
    fn styles_take_no_room() {
        assert_eq!(drawn_width("#[fg=red bold]ab#[default] c"), 4);
        assert_eq!(clip("abcdefgh", 5), "abcd…");
        assert_eq!(clip("abc", 5), "abc");
    }
}
