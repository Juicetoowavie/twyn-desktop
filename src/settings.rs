//! Settings (your twyn's name, model, what it's for, theme, your Me page, What's new, and the
//! danger zone)
//! and the Me page editor. Everything they change lives on this computer.
use crate::{
    App, changelog,
    models::{self, Use},
    persona,
    ui::{self, centered, frost, th},
};
use crossterm::event::{KeyCode as K, KeyEvent, KeyModifiers};
use ratatui::{
    prelude::*,
    widgets::{Block, BorderType, Clear, Paragraph, Wrap},
};
use tui_textarea::TextArea;

#[derive(Default)]
pub struct State {
    pub selected: usize,
    /// Renaming your twyn: the name being typed.
    pub renaming: Option<String>,
    /// Changing what Twyn is for: the row the cursor is on, and which uses are picked.
    pub picking: Option<(usize, [bool; Use::ALL.len()])>,
    /// Factory reset asked for: what has been typed to confirm.
    pub confirm: Option<String>,
    pub note: String,
    /// Reading What's new: how many lines it is scrolled down.
    pub whats_new: Option<u16>,
    /// The furthest What's new can scroll at the last drawn size.
    whats_new_max: std::cell::Cell<u16>,
}

#[derive(Clone, Copy, PartialEq)]
enum Row {
    Name,
    Model,
    Uses,
    Theme,
    Me,
    WhatsNew,
    Feedback,
    Report,
    Reset,
}
const ROWS: [Row; 9] = [
    Row::Name,
    Row::Model,
    Row::Uses,
    Row::Theme,
    Row::Me,
    Row::WhatsNew,
    Row::Feedback,
    Row::Report,
    Row::Reset,
];
const CONFIRM_WORD: &str = "RESET";

/// What a key press in Settings asks the app to do.
pub enum Action {
    None,
    Home,
    Models,
    /// Save what Twyn is mostly for, which steers the recommended model.
    Uses(Vec<Use>),
    Me,
    Theme(&'static str),
    /// Open a ready-to-send feedback email to the project.
    Feedback,
    /// Save and copy a problem report for the developer.
    Report,
    FactoryReset,
}

pub fn key(s: &mut State, model: &str, uses: &[Use], code: K) -> Action {
    if let Some(offset) = &mut s.whats_new {
        let max = s.whats_new_max.get();
        let page = 10;
        // The terminal may have grown since it was scrolled.
        *offset = (*offset).min(max);
        match code {
            K::Esc | K::Backspace | K::Left => s.whats_new = None,
            K::Up => *offset = offset.saturating_sub(1),
            K::Down => *offset = offset.saturating_add(1).min(max),
            K::PageUp => *offset = offset.saturating_sub(page),
            K::PageDown | K::Char(' ') => *offset = offset.saturating_add(page).min(max),
            K::Home => *offset = 0,
            K::End => *offset = max,
            _ => {}
        }
        return Action::None;
    }
    if let Some(typed) = &mut s.confirm {
        match code {
            K::Esc => s.confirm = None,
            K::Backspace => {
                typed.pop();
            }
            K::Enter if typed.trim() == CONFIRM_WORD => {
                s.confirm = None;
                return Action::FactoryReset;
            }
            K::Char(c) if typed.len() < 12 => typed.push(c.to_ascii_uppercase()),
            _ => {}
        }
        return Action::None;
    }
    if let Some((cursor, picked)) = &mut s.picking {
        let n = Use::ALL.len();
        match code {
            K::Esc => s.picking = None,
            K::Up => *cursor = (*cursor + n - 1) % n,
            K::Down => *cursor = (*cursor + 1) % n,
            K::Char(' ') => picked[*cursor] = !picked[*cursor],
            K::Enter => {
                let chosen = Use::ALL
                    .into_iter()
                    .zip(*picked)
                    .filter_map(|(u, on)| on.then_some(u))
                    .collect();
                s.picking = None;
                return Action::Uses(chosen);
            }
            _ => {}
        }
        return Action::None;
    }
    if let Some(name) = &mut s.renaming {
        match code {
            K::Esc => s.renaming = None,
            K::Backspace => {
                name.pop();
            }
            K::Enter if !name.trim().is_empty() => {
                s.note = match persona::set_name(model, name) {
                    Ok(()) => format!("Your twyn is now {}", name.trim()),
                    Err(e) => format!("Couldn't save the name: {e}"),
                };
                s.renaming = None;
            }
            K::Char(c) if !c.is_control() && name.chars().count() < 24 => name.push(c),
            _ => {}
        }
        return Action::None;
    }
    s.note.clear();
    let row = ROWS[s.selected.min(ROWS.len() - 1)];
    let cycle = |step: isize| {
        let now = ui::THEMES
            .iter()
            .position(|t| t.name == ui::theme_name())
            .unwrap_or(0) as isize;
        let n = ui::THEMES.len() as isize;
        Action::Theme(ui::THEMES[((now + step).rem_euclid(n)) as usize].name)
    };
    match code {
        K::Esc => Action::Home,
        K::Up => {
            s.selected = s.selected.saturating_sub(1);
            Action::None
        }
        K::Down => {
            s.selected = (s.selected + 1).min(ROWS.len() - 1);
            Action::None
        }
        K::Left if row == Row::Theme => cycle(-1),
        K::Right if row == Row::Theme => cycle(1),
        K::Enter => match row {
            Row::Name => {
                s.renaming = Some(persona::name(model).unwrap_or_default());
                Action::None
            }
            Row::Model => Action::Models,
            Row::Uses => {
                s.picking = Some((0, Use::ALL.map(|u| uses.contains(&u))));
                Action::None
            }
            Row::Theme => cycle(1),
            Row::Me => Action::Me,
            Row::WhatsNew => {
                s.whats_new = Some(0);
                Action::None
            }
            Row::Feedback => Action::Feedback,
            Row::Report => Action::Report,
            Row::Reset => {
                s.confirm = Some(String::new());
                Action::None
            }
        },
        _ => Action::None,
    }
}

pub fn draw(f: &mut Frame, area: Rect, app: &App) {
    let s = &app.settings;
    if let Some(offset) = s.whats_new {
        draw_whats_new(f, area, s, offset);
        return;
    }
    let col = centered(area, 64);
    let model_label = models::catalog()
        .into_iter()
        .find(|m| m.id == app.model)
        .map_or(app.model.clone(), |m| format!("{} · {}", m.title, m.label));
    let name = persona::name(&app.model).unwrap_or_else(|| "Twyn".into());
    let value = |row: Row| -> String {
        match row {
            Row::Name => match &s.renaming {
                Some(typed) => format!("{typed}▍"),
                None => name.clone(),
            },
            Row::Model => model_label.clone(),
            Row::Uses => describe_uses(&app.uses),
            Row::Theme => format!("‹ {} ›", ui::theme_name()),
            Row::Me => "your name, interests, what your twyns know".into(),
            Row::WhatsNew => format!("version {} · release notes", changelog::VERSION),
            Row::Feedback => "tell us what broke or what you'd like".into(),
            Row::Report => "for when something goes wrong: no chats included".into(),
            Row::Reset => "erase everything and start fresh".into(),
        }
    };
    let label = |row: Row| match row {
        Row::Name => "Your twyn's name",
        Row::Model => "Model",
        Row::Uses => "Mostly for",
        Row::Theme => "Theme",
        Row::Me => "Me",
        Row::WhatsNew => "What's new",
        Row::Feedback => "Send feedback",
        Row::Report => "Send a problem report",
        Row::Reset => "Factory reset Twyn",
    };
    let mut lines = vec![
        Line::from(vec![
            "◈ ".fg(th().accent).bold(),
            "Settings".fg(th().text).bold(),
        ]),
        Line::default(),
    ];
    for (i, row) in ROWS.iter().enumerate() {
        if *row == Row::Reset {
            lines.push(Line::default());
            lines.push(Line::from("Danger zone".fg(th().bad).bold()));
        }
        let on = i == s.selected;
        let danger = *row == Row::Reset;
        let tc = match (on, danger) {
            (_, true) => th().bad,
            (true, _) => th().accent,
            _ => th().text,
        };
        let left = format!("{}{:<20}", if on { "› " } else { "  " }, label(*row));
        let room = (col.width as usize).saturating_sub(left.len() + 2);
        lines.push(Line::from(vec![
            left.fg(tc).bold(),
            ui::fit(&value(*row), room).fg(if on { th().text } else { th().dim }),
        ]));
        // Picking what it's for: the choices open up under the row, lined up with its value.
        if let (Row::Uses, Some((cursor, picked))) = (row, &s.picking) {
            for (j, u) in Use::ALL.into_iter().enumerate() {
                let here = j == *cursor;
                lines.push(Line::from(vec![
                    format!("{:<20}{}", "", if here { "› " } else { "  " }).fg(th().accent),
                    if picked[j] { "● " } else { "○ " }.fg(if picked[j] {
                        th().accent
                    } else {
                        th().dim
                    }),
                    u.label().fg(if here { th().text } else { th().dim }),
                ]));
            }
        }
    }
    lines.push(Line::default());
    if !s.note.is_empty() {
        lines.push(Line::from(s.note.clone().fg(th().accent)));
    }
    let h = lines.len() as u16;
    let r = Rect {
        y: area.y + area.height.saturating_sub(h + 2) / 2,
        height: h.min(area.height),
        ..col
    };
    f.render_widget(Paragraph::new(lines), r);
    let hint = if s.renaming.is_some() {
        "type a name · Enter save · Esc cancel"
    } else if s.picking.is_some() {
        "↑↓ move · Space pick · Enter save · Esc cancel"
    } else {
        "↑↓ choose · Enter open · ←→ change theme · Esc home"
    };
    hint_line(f, area, hint);
    if let Some(typed) = &s.confirm {
        confirm_card(f, area, typed);
    }
}

/// What Twyn is mostly for, as the Settings row shows it.
fn describe_uses(uses: &[Use]) -> String {
    if uses.is_empty() {
        return "anything: a good all-rounder".into();
    }
    let words: Vec<&str> = uses.iter().map(|u| u.words()).collect();
    models::and_list(&words)
}

/// Settings → What's new: the built-in changelog, scrollable, newest release first.
fn draw_whats_new(f: &mut Frame, area: Rect, s: &State, offset: u16) {
    let col = centered(area, 72);
    let mut lines = vec![];
    // The file's own "# Changelog" title is replaced by this page's heading.
    for l in changelog::CHANGELOG
        .lines()
        .filter(|l| !l.starts_with("# "))
    {
        lines.push(if let Some(h) = l.strip_prefix("## ") {
            Line::from(h.to_string().fg(th().accent).bold())
        } else if let Some(item) = l.strip_prefix("- ") {
            Line::from(vec!["• ".fg(th().accent), item.to_string().fg(th().text)])
        } else {
            Line::from(l.to_string().fg(th().text))
        });
    }
    let head = Rect {
        y: area.y + 1,
        height: 1.min(area.height),
        ..col
    };
    f.render_widget(
        Paragraph::new(Line::from(vec![
            "◈ ".fg(th().accent).bold(),
            "What's new".fg(th().text).bold(),
            format!("  ·  version {}", changelog::VERSION).fg(th().dim),
        ])),
        head,
    );
    // Between the heading and the key hints on the last line.
    let body = Rect {
        y: area.y + 3,
        height: area.height.saturating_sub(5),
        ..col
    };
    let text = Paragraph::new(lines).wrap(Wrap { trim: false });
    let max = text
        .line_count(body.width)
        .saturating_sub(body.height as usize)
        .min(u16::MAX as usize) as u16;
    s.whats_new_max.set(max);
    if body.height > 0 {
        f.render_widget(text.scroll((offset.min(max), 0)), body);
    }
    let hint = if max > 0 {
        "↑↓ scroll · PgUp PgDn page · Esc back to Settings"
    } else {
        "Esc back to Settings"
    };
    hint_line(f, area, hint);
}

/// The last step before erasing everything: say exactly what goes, and make it deliberate.
fn confirm_card(f: &mut Frame, area: Rect, typed: &str) {
    let w = centered(area, 60);
    let r = Rect {
        y: area.y + area.height.saturating_sub(12) / 2,
        height: 11.min(area.height),
        ..w
    };
    f.render_widget(Clear, r);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(th().bad))
        .title(" Factory reset ".fg(th().bad).bold())
        .bg(th().raised);
    let ready = typed.trim() == CONFIRM_WORD;
    let text = vec![
        Line::from("This erases everything Twyn keeps on this computer:".fg(th().text)),
        Line::from(
            "all chats, downloaded models, your twyns, your Me page and settings.".fg(th().text),
        ),
        Line::from(
            "Twyn starts over like the very first time. Nothing outside Twyn is touched."
                .fg(th().dim),
        ),
        Line::default(),
        Line::from(vec![
            format!("Type {CONFIRM_WORD} to confirm:  ").fg(th().text),
            typed
                .to_string()
                .fg(if ready { th().bad } else { th().text })
                .bold(),
            "▍".fg(th().bad),
        ]),
        Line::default(),
        Line::from(
            if ready {
                "Enter erase everything · Esc cancel"
            } else {
                "Esc cancel"
            }
            .fg(th().dim),
        ),
    ];
    f.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: true }).block(block),
        r,
    );
    frost(f, r, th().bad);
}

/// Open the Me page editor on the saved page.
pub fn open_me() -> TextArea<'static> {
    let mut t = TextArea::from(persona::me().lines().map(String::from).collect::<Vec<_>>());
    t.set_cursor_line_style(Style::new());
    t
}

/// Keys for the Me page. Returns true when the user is done (saved and leaving).
pub fn me_key(t: &mut TextArea<'static>, k: KeyEvent) -> std::io::Result<bool> {
    let save = || persona::save_me(&(t.lines().join("\n") + "\n"));
    match k.code {
        K::Esc => {
            save()?;
            Ok(true)
        }
        K::Char('s') if k.modifiers.contains(KeyModifiers::CONTROL) => {
            save()?;
            Ok(false)
        }
        _ => {
            t.input(k);
            Ok(false)
        }
    }
}

pub fn draw_me(f: &mut Frame, area: Rect, app: &App) {
    let Some(t) = &app.me else { return };
    let col = centered(area, 72);
    let [head, _, body, _, foot] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(6),
        Constraint::Length(1),
        Constraint::Length(2),
    ])
    .areas(Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(2),
        ..col
    });
    f.render_widget(
        Paragraph::new(Line::from(vec![
            "◈ ".fg(th().accent).bold(),
            "Me".fg(th().text).bold(),
        ])),
        head,
    );
    let mut t = t.clone();
    t.set_block(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(Style::new().fg(th().accent))
            .bg(th().raised),
    );
    t.set_style(Style::new().fg(th().text).bg(th().raised));
    t.set_cursor_style(Style::new().bg(th().accent));
    f.render_widget(&t, body);
    frost(f, body, th().accent);
    f.render_widget(
        Paragraph::new(
            "Everything here stays on this computer. Your twyns read it so they know you, \
             and add what they learn as you talk."
                .fg(th().dim),
        )
        .wrap(Wrap { trim: true }),
        foot,
    );
    hint_line(f, area, "type to edit · ^S save · Esc save and go back");
}

fn hint_line(f: &mut Frame, area: Rect, hint: &str) {
    f.render_widget(
        Paragraph::new(hint.fg(th().dim)).centered(),
        Rect {
            y: area.bottom().saturating_sub(1),
            height: 1,
            ..area
        },
    );
}

#[test]
fn changing_what_twyn_is_for() {
    let mut s = State {
        selected: ROWS.iter().position(|r| *r == Row::Uses).unwrap(),
        ..Default::default()
    };
    // Opens on what's saved now.
    assert!(matches!(
        key(&mut s, "m", &[Use::Coding], K::Enter),
        Action::None
    ));
    let (_, picked) = s.picking.unwrap();
    assert_eq!(picked, Use::ALL.map(|u| u == Use::Coding));
    // Move to writing, pick it, untick coding, save.
    let writing = Use::ALL.iter().position(|u| *u == Use::Writing).unwrap();
    let coding = Use::ALL.iter().position(|u| *u == Use::Coding).unwrap();
    for _ in 0..writing {
        key(&mut s, "m", &[], K::Down);
    }
    key(&mut s, "m", &[], K::Char(' '));
    for _ in coding..writing {
        key(&mut s, "m", &[], K::Up);
    }
    key(&mut s, "m", &[], K::Char(' '));
    match key(&mut s, "m", &[], K::Enter) {
        Action::Uses(u) => assert_eq!(u, vec![Use::Writing]),
        _ => panic!("expected the uses to be saved"),
    }
    assert!(s.picking.is_none());
    // Esc leaves without saving.
    key(&mut s, "m", &[Use::Writing], K::Enter);
    key(&mut s, "m", &[], K::Char(' '));
    assert!(matches!(key(&mut s, "m", &[], K::Esc), Action::None));
    assert!(s.picking.is_none());
    assert_eq!(describe_uses(&[]), "anything: a good all-rounder");
    assert_eq!(
        describe_uses(&[Use::Coding, Use::Documents]),
        "coding and long documents"
    );
}
