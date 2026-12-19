//! The TUI: a fuzzy snippet picker and a per-parameter form.
//!
//! Screens:
//! - **picker** — type to filter snippets, ↑/↓ to move, enter to select
//! - **form** — one field per `@param`, enter advances (and submits on the
//!   last field), ←/→ cycle choice fields, esc goes back to the picker
//!
//! The terminal is put into raw mode with the alternate screen while a screen
//! is active and restored before a snippet runs, so the snippet's output lands
//! on the normal screen; kipple exits after the snippet finishes.

use std::collections::HashMap;
use std::io::{self, Stdout};
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, List, ListItem, ListState, Paragraph};
use ratatui::{Frame, Terminal};

use crate::fuzzy;
use crate::snippet::{ParamKind, Snippet, Widget, is_true};

type Term = Terminal<CrosstermBackend<Stdout>>;

/// Style of the box borders that frame the picker and unfocused form fields.
/// Bright black (ANSI 8), which terminal palettes map to a dark grey -- Moonfly
/// has #323437 on a #1c1c1c background -- so the frames recede behind the text
/// instead of drawing in the default foreground, usually near-white. A focused
/// field keeps its cyan border as the focus cue.
const BORDER: Style = Style::new().fg(Color::DarkGray);

static PANIC_HOOK_SET: AtomicBool = AtomicBool::new(false);

pub enum FormOutcome {
    Submit(Vec<String>),
    Back,
    Quit,
}

pub struct Tui {
    terminal: Term,
    active: bool,
}

impl Tui {
    pub fn new() -> Result<Tui, String> {
        if !PANIC_HOOK_SET.swap(true, Ordering::SeqCst) {
            let original = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                let _ = disable_raw_mode();
                let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableBracketedPaste);
                original(info);
            }));
        }
        enable_raw_mode().map_err(|e| e.to_string())?;
        let mut stdout = io::stdout();
        execute!(stdout, EnterAlternateScreen, EnableBracketedPaste).map_err(|e| e.to_string())?;
        let mut terminal =
            Terminal::new(CrosstermBackend::new(stdout)).map_err(|e| e.to_string())?;
        // Force a full repaint: without this, stale cells from a previous
        // screen survive on terminals that do not clear the alternate screen.
        terminal.clear().map_err(|e| e.to_string())?;
        Ok(Tui {
            terminal,
            active: true,
        })
    }

    /// Restore the terminal. Idempotent, so it is safe to call on every exit path.
    pub fn restore(&mut self) -> Result<(), String> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        disable_raw_mode().map_err(|e| e.to_string())?;
        execute!(
            self.terminal.backend_mut(),
            LeaveAlternateScreen,
            DisableBracketedPaste
        )
        .map_err(|e| e.to_string())?;
        self.terminal.show_cursor().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Fuzzy snippet picker. Returns the chosen index, or `None` on esc/ctrl-c.
    pub fn pick(
        &mut self,
        snippets: &[Snippet],
        parse_errors: usize,
    ) -> Result<Option<usize>, String> {
        let mut st = Picker::new(snippets);
        loop {
            self.terminal
                .draw(|f| draw_picker(f, &mut st, snippets, parse_errors))
                .map_err(|e| e.to_string())?;
            let ev = event::read().map_err(|e| e.to_string())?;
            match ev {
                Event::Key(k) if is_press(&k) => match k.code {
                    KeyCode::Esc => return Ok(None),
                    KeyCode::Char('c') if ctrl(&k) => return Ok(None),
                    KeyCode::Enter => {
                        if let Some(&i) = st.matches.get(st.selected) {
                            return Ok(Some(i));
                        }
                    }
                    KeyCode::Down | KeyCode::Char('n') if ctrl(&k) || k.code == KeyCode::Down => {
                        st.move_by(1)
                    }
                    KeyCode::Up | KeyCode::Char('p') if ctrl(&k) || k.code == KeyCode::Up => {
                        st.move_by(-1)
                    }
                    KeyCode::Char(c) if plain(&k) => {
                        st.query.insert(c);
                        st.refilter(snippets);
                    }
                    KeyCode::Backspace => {
                        st.query.backspace();
                        st.refilter(snippets);
                    }
                    KeyCode::Delete => {
                        st.query.delete();
                        st.refilter(snippets);
                    }
                    KeyCode::Left => st.query.left(),
                    KeyCode::Right => st.query.right(),
                    KeyCode::Home => st.query.home(),
                    KeyCode::End => st.query.end(),
                    KeyCode::Char('u') if ctrl(&k) => {
                        st.query.clear();
                        st.refilter(snippets);
                    }
                    _ => {}
                },
                Event::Paste(s) => {
                    for c in s.chars() {
                        if c != '\n' && c != '\r' {
                            st.query.insert(c);
                        }
                    }
                    st.refilter(snippets);
                }
                _ => {}
            }
        }
    }

    /// Parameter form for one snippet. Prefills values from `given`.
    pub fn form(
        &mut self,
        snippet: &Snippet,
        given: &HashMap<String, String>,
    ) -> Result<FormOutcome, String> {
        let mut st = Form::new(snippet, given);
        loop {
            self.terminal
                .draw(|f| draw_form(f, &mut st, snippet))
                .map_err(|e| e.to_string())?;
            let ev = event::read().map_err(|e| e.to_string())?;
            match ev {
                Event::Key(k) if is_press(&k) => match st.key(k, snippet) {
                    KeyResult::Continue => {}
                    KeyResult::Back => return Ok(FormOutcome::Back),
                    KeyResult::Quit => return Ok(FormOutcome::Quit),
                    KeyResult::Submit(values) => return Ok(FormOutcome::Submit(values)),
                },
                Event::Paste(s) => st.paste(&s),
                _ => {}
            }
        }
    }
}

fn is_press(k: &KeyEvent) -> bool {
    matches!(k.kind, KeyEventKind::Press | KeyEventKind::Repeat)
}

fn ctrl(k: &KeyEvent) -> bool {
    k.modifiers.contains(KeyModifiers::CONTROL)
}

/// A plain key press: no modifiers other than shift.
fn plain(k: &KeyEvent) -> bool {
    k.modifiers.difference(KeyModifiers::SHIFT).is_empty()
}

// ---------------------------------------------------------------- text input

#[derive(Default)]
struct TextInput {
    value: String,
    /// Cursor position, counted in chars.
    cursor: usize,
}

impl TextInput {
    fn new(value: String) -> Self {
        let cursor = value.chars().count();
        TextInput { value, cursor }
    }

    fn insert(&mut self, c: char) {
        let b = byte_at(&self.value, self.cursor);
        self.value.insert(b, c);
        self.cursor += 1;
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            let b = byte_at(&self.value, self.cursor - 1);
            self.value.remove(b);
            self.cursor -= 1;
        }
    }

    fn delete(&mut self) {
        if self.cursor < self.value.chars().count() {
            let b = byte_at(&self.value, self.cursor);
            self.value.remove(b);
        }
    }

    fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    fn right(&mut self) {
        if self.cursor < self.value.chars().count() {
            self.cursor += 1;
        }
    }

    fn home(&mut self) {
        self.cursor = 0;
    }

    fn end(&mut self) {
        self.cursor = self.value.chars().count();
    }

    fn clear(&mut self) {
        self.value.clear();
        self.cursor = 0;
    }

    /// Value with a reverse-video cursor character at the cursor position.
    fn spans(&self) -> Vec<Span<'static>> {
        let count = self.value.chars().count();
        let (before, at, after) = if self.cursor < count {
            let b = byte_at(&self.value, self.cursor);
            let (head, tail) = self.value.split_at(b);
            let mut it = tail.chars();
            let c = it.next().expect("tail starts with a char");
            (head.to_string(), c.to_string(), it.as_str().to_string())
        } else {
            (self.value.clone(), " ".to_string(), String::new())
        };
        vec![
            Span::raw(before),
            Span::styled(at, Style::new().reversed()),
            Span::raw(after),
        ]
    }
}

fn byte_at(s: &str, idx: usize) -> usize {
    s.char_indices().nth(idx).map(|(b, _)| b).unwrap_or(s.len())
}

// ------------------------------------------------------------------- picker

struct Picker {
    query: TextInput,
    matches: Vec<usize>,
    selected: usize,
    list_state: ListState,
}

impl Picker {
    fn new(snippets: &[Snippet]) -> Self {
        let matches = fuzzy::rank_snippets("", snippets);
        let mut list_state = ListState::default();
        list_state.select(if matches.is_empty() { None } else { Some(0) });
        Picker {
            query: TextInput::default(),
            matches,
            selected: 0,
            list_state,
        }
    }

    fn refilter(&mut self, snippets: &[Snippet]) {
        self.matches = fuzzy::rank_snippets(&self.query.value, snippets);
        self.selected = 0;
        self.list_state = ListState::default();
        self.list_state.select(if self.matches.is_empty() {
            None
        } else {
            Some(0)
        });
    }

    fn move_by(&mut self, delta: i32) {
        if self.matches.is_empty() {
            return;
        }
        let len = self.matches.len() as i32;
        let cur = self.selected as i32;
        self.selected = (((cur + delta) % len + len) % len) as usize;
        self.list_state.select(Some(self.selected));
    }
}

fn draw_picker(
    f: &mut Frame,
    st: &mut Picker,
    snippets: &[Snippet],
    parse_errors: usize,
) {
    let area = f.area();
    let chunks = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(area);

    let mut q = vec![Span::styled(" ❯ ", Style::new().fg(Color::Cyan).bold())];
    q.extend(st.query.spans());
    f.render_widget(
        Paragraph::new(Line::from(q))
            .block(
                Block::bordered()
                    .border_style(BORDER)
                    .title(format!(" kipple · {} snippets ", snippets.len())),
            ),
        chunks[0],
    );

    if st.matches.is_empty() {
        f.render_widget(
            Paragraph::new(Span::styled("no matches", Style::new().dim()))
                .block(Block::bordered().border_style(BORDER).title(" snippets ")),
            chunks[1],
        );
    } else {
        let name_w = snippets
            .iter()
            .map(|s| s.name.chars().count())
            .max()
            .unwrap_or(0);
        let items: Vec<ListItem> = st
            .matches
            .iter()
            .map(|&i| {
                let s = &snippets[i];
                ListItem::new(Line::from(vec![
                    Span::styled(
                        format!("{:width$}", s.name, width = name_w),
                        Style::new().bold(),
                    ),
                    Span::raw("  "),
                    Span::styled(s.description.clone(), Style::new().dim()),
                ]))
            })
            .collect();
        let list = List::new(items)
            .block(Block::bordered().border_style(BORDER).title(" snippets "))
            .highlight_style(
                Style::new()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .bold()
                    .not_dim(),
            )
            .highlight_symbol("▶ ");
        f.render_stateful_widget(list, chunks[1], &mut st.list_state);
    }

    let mut info: Vec<Span> = Vec::new();
    if parse_errors > 0 {
        info.push(Span::styled(
            format!("⚠ {parse_errors} file(s) failed to parse — see `kipple list`"),
            Style::new().fg(Color::Yellow),
        ));
    }
    if info.is_empty() {
        info.push(Span::styled("pick a snippet to run", Style::new().dim()));
    }
    f.render_widget(Paragraph::new(Line::from(info)), chunks[2]);

    let footer = Line::from(vec![
        Span::styled(
            "type to filter · ↑/↓ move · enter select · esc quit",
            Style::new().dim(),
        ),
        Span::raw("   "),
        Span::styled(
            format!("{}/{} shown", st.matches.len(), snippets.len()),
            Style::new().dim(),
        ),
    ]);
    f.render_widget(Paragraph::new(footer), chunks[3]);
}

// --------------------------------------------------------------------- form

enum FormField {
    Text(TextInput),
    Choice(usize),
    Bool(bool),
}

struct Form {
    fields: Vec<FormField>,
    focus: usize,
    offset: usize,
    error: Option<String>,
}

enum KeyResult {
    Continue,
    Back,
    Quit,
    Submit(Vec<String>),
}

impl Form {
    fn new(snippet: &Snippet, given: &HashMap<String, String>) -> Self {
        let fields = snippet
            .params
            .iter()
            .map(|p| {
                // `-p` keys may drop the leading dashes of a flag name
                let given_v = given
                    .get(&p.name)
                    .or_else(|| given.get(p.name.trim_start_matches('-')));
                match p.widget() {
                    Widget::Select => {
                        let sel = given_v
                            .map(String::as_str)
                            .and_then(|v| p.choices.iter().position(|c| c.as_str() == v))
                            .or_else(|| {
                                p.default
                                    .as_ref()
                                    .and_then(|d| p.choices.iter().position(|c| c == d))
                            })
                            .unwrap_or(0);
                        FormField::Choice(sel)
                    }
                    Widget::Checkbox => {
                        let v = given_v
                            .cloned()
                            .or_else(|| p.default.clone())
                            .unwrap_or_default();
                        FormField::Bool(is_true(&v))
                    }
                    Widget::Text => {
                        let v = given_v
                            .cloned()
                            .or_else(|| p.default.clone())
                            .unwrap_or_default();
                        FormField::Text(TextInput::new(v))
                    }
                }
            })
            .collect();
        Form {
            fields,
            focus: 0,
            offset: 0,
            error: None,
        }
    }

    fn key(&mut self, k: KeyEvent, snippet: &Snippet) -> KeyResult {
        if self.fields.is_empty() {
            return KeyResult::Submit(Vec::new());
        }
        match k.code {
            KeyCode::Esc => return KeyResult::Back,
            KeyCode::Char('c') if ctrl(&k) => return KeyResult::Quit,
            KeyCode::Enter => {
                if self.focus + 1 >= self.fields.len() {
                    return self.submit(snippet);
                }
                self.focus += 1;
            }
            KeyCode::Tab | KeyCode::Down => {
                self.focus = (self.focus + 1) % self.fields.len();
            }
            KeyCode::BackTab | KeyCode::Up => {
                self.focus = (self.focus + self.fields.len() - 1) % self.fields.len();
            }
            _ => self.edit_key(k, snippet),
        }
        self.error = None;
        KeyResult::Continue
    }

    fn edit_key(&mut self, k: KeyEvent, snippet: &Snippet) {
        let is_plain = plain(&k);
        match &mut self.fields[self.focus] {
            FormField::Text(input) => match k.code {
                KeyCode::Char(c) if is_plain => input.insert(c),
                KeyCode::Char('u') if ctrl(&k) => input.clear(),
                KeyCode::Backspace => input.backspace(),
                KeyCode::Delete => input.delete(),
                KeyCode::Left => input.left(),
                KeyCode::Right => input.right(),
                KeyCode::Home => input.home(),
                KeyCode::End => input.end(),
                _ => {}
            },
            FormField::Choice(sel) => {
                let choices = &snippet.params[self.focus].choices;
                match k.code {
                    KeyCode::Left => {
                        *sel = if *sel == 0 {
                            choices.len() - 1
                        } else {
                            *sel - 1
                        }
                    }
                    KeyCode::Right => *sel = (*sel + 1) % choices.len(),
                    KeyCode::Home => *sel = 0,
                    KeyCode::End => *sel = choices.len() - 1,
                    _ => {}
                }
            }
            FormField::Bool(b) => match k.code {
                KeyCode::Char(' ') | KeyCode::Left | KeyCode::Right => *b = !*b,
                KeyCode::Home => *b = false,
                KeyCode::End => *b = true,
                _ => {}
            },
        }
    }

    fn paste(&mut self, s: &str) {
        if let FormField::Text(input) = &mut self.fields[self.focus] {
            for c in s.chars() {
                if c != '\n' && c != '\r' {
                    input.insert(c);
                }
            }
        }
    }

    fn submit(&mut self, snippet: &Snippet) -> KeyResult {
        let values: Vec<String> = snippet
            .params
            .iter()
            .zip(&self.fields)
            .map(|(p, f)| match f {
                FormField::Text(t) => t.value.clone(),
                FormField::Choice(sel) => p.choices[*sel].clone(),
                FormField::Bool(b) => if *b { "true" } else { "false" }.to_string(),
            })
            .collect();
        match snippet.validate(&values) {
            Ok(()) => KeyResult::Submit(values),
            Err(e) => {
                self.error = Some(e);
                KeyResult::Continue
            }
        }
    }
}

fn draw_form(f: &mut Frame, st: &mut Form, snippet: &Snippet) {
    let area = f.area();
    let chunks = Layout::vertical([
        Constraint::Length(2),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(area);

    let mut l1 = vec![
        Span::styled(
            format!("▌ {}", snippet.name),
            Style::new().fg(Color::Cyan).bold(),
        ),
        Span::styled(
            format!("  {} parameters", snippet.params.len()),
            Style::new().dim(),
        ),
    ];
    let _ = &mut l1;
    let desc = if snippet.description.is_empty() {
        snippet.path.display().to_string()
    } else {
        snippet.description.clone()
    };
    let header = vec![
        Line::from(l1),
        Line::from(Span::styled(desc, Style::new().dim())),
    ];
    f.render_widget(Paragraph::new(header), chunks[0]);

    draw_fields(f, chunks[1], st, snippet);

    let footer = match &st.error {
        Some(e) => Line::from(Span::styled(format!("✗ {e}"), Style::new().fg(Color::Red))),
        None => {
            let mut spans = vec![Span::styled(
                "enter next/submit · tab next · esc back · ctrl+c quit",
                Style::new().dim(),
            )];
            match st.fields.get(st.focus) {
                Some(FormField::Choice(_)) => {
                    spans.push(Span::styled("  ←/→ option", Style::new().dim()));
                }
                Some(FormField::Bool(_)) => {
                    spans.push(Span::styled("  space toggle", Style::new().dim()));
                }
                _ => {}
            }
            Line::from(spans)
        }
    };
    f.render_widget(Paragraph::new(footer), chunks[2]);
}

/// Each field is a label line, a 3-line input block and a blank gap (5 lines).
fn draw_fields(f: &mut Frame, area: Rect, st: &mut Form, snippet: &Snippet) {
    const PER: u16 = 5;
    if area.height < 4 || snippet.params.is_empty() {
        return;
    }
    let visible = ((area.height / PER) as usize).max(1);
    let n = snippet.params.len();
    let max_offset = n.saturating_sub(visible);
    st.offset = st.offset.min(max_offset);
    if st.focus < st.offset {
        st.offset = st.focus;
    }
    if st.focus >= st.offset + visible {
        st.offset = st.focus + 1 - visible;
    }

    for i in st.offset..n {
        let row = (i - st.offset) as u16;
        let y = area.y + row * PER;
        if y + 4 > area.bottom() {
            break;
        }
        let focused = i == st.focus;
        let p = &snippet.params[i];

        let mut spans = vec![Span::styled(
            p.name.clone(),
            if focused {
                Style::new().bold()
            } else {
                Style::new()
            },
        )];
        if p.required {
            spans.push(Span::styled(" *", Style::new().fg(Color::Red)));
        }
        match p.kind {
            ParamKind::Int => spans.push(Span::styled(" int", Style::new().dim())),
            ParamKind::Float => spans.push(Span::styled(" float", Style::new().dim())),
            ParamKind::Str | ParamKind::Bool => {}
        }
        if !p.choices.is_empty() {
            spans.push(Span::styled(" [choice]", Style::new().dim()));
        }
        if !p.description.is_empty() {
            spans.push(Span::styled(
                format!("  — {}", p.description),
                Style::new().dim(),
            ));
        }
        f.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect {
                x: area.x,
                y,
                width: area.width,
                height: 1,
            },
        );

        let input_area = Rect {
            x: area.x,
            y: y + 1,
            width: area.width,
            height: 3,
        };
        let border_style = if focused {
            Style::new().fg(Color::Cyan)
        } else {
            BORDER
        };
        let block = Block::bordered().border_style(border_style);
        let content: Line = match &st.fields[i] {
            FormField::Text(t) => Line::from(t.spans()),
            FormField::Choice(sel) => {
                let mut spans: Vec<Span> = Vec::new();
                for (j, c) in p.choices.iter().enumerate() {
                    if j > 0 {
                        spans.push(Span::raw("  "));
                    }
                    let style = if j == *sel {
                        Style::new().fg(Color::Black).bg(Color::Cyan).bold()
                    } else {
                        Style::new().dim()
                    };
                    spans.push(Span::styled(c.clone(), style));
                }
                Line::from(spans)
            }
            FormField::Bool(b) => Line::from(Span::styled(
                if *b { "[x] true" } else { "[ ] false" },
                if *b {
                    Style::new().fg(Color::Cyan).bold()
                } else {
                    Style::new().dim()
                },
            )),
        };
        f.render_widget(Paragraph::new(content).block(block), input_area);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snippet::parse_str;
    use std::path::Path;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn snippet(src: &str) -> Snippet {
        parse_str("t", Path::new("t.sh"), src).unwrap()
    }

    #[test]
    fn text_input_edits_and_moves_cursor() {
        let mut t = TextInput::default();
        for c in "abc".chars() {
            t.insert(c);
        }
        assert_eq!(t.value, "abc");
        t.left();
        t.insert('X');
        assert_eq!(t.value, "abXc");
        t.backspace();
        assert_eq!(t.value, "abc");
        t.home();
        t.delete();
        assert_eq!(t.value, "bc");
        t.end();
        t.insert('!');
        assert_eq!(t.value, "bc!");
        t.clear();
        assert_eq!(t.value, "");
        assert_eq!(t.cursor, 0);
    }

    #[test]
    fn choice_field_cycles_and_submits() {
        let sn = snippet("#!/bin/sh\n# @param lang ? en | fr | es - l\necho $1\n");
        let mut form = Form::new(&sn, &HashMap::new());
        assert!(matches!(form.key(key(KeyCode::Right), &sn), KeyResult::Continue));
        assert!(matches!(form.key(key(KeyCode::Right), &sn), KeyResult::Continue));
        assert!(matches!(form.key(key(KeyCode::Left), &sn), KeyResult::Continue));
        match form.key(key(KeyCode::Enter), &sn) {
            KeyResult::Submit(values) => assert_eq!(values, vec!["fr"]),
            _ => panic!("expected submit"),
        }
    }

    #[test]
    fn checkbox_toggles() {
        let sn = snippet("#!/bin/sh\n# @--wrap - w\necho $1\n");
        let mut form = Form::new(&sn, &HashMap::new());
        assert!(matches!(form.key(key(KeyCode::Char(' ')), &sn), KeyResult::Continue));
        match form.key(key(KeyCode::Enter), &sn) {
            KeyResult::Submit(values) => assert_eq!(values, vec!["true"]),
            _ => panic!("expected submit"),
        }
    }

    #[test]
    fn invalid_value_keeps_form_open_with_error() {
        let sn = snippet("#!/bin/sh\n# @param port:int - p\necho $1\n");
        let mut form = Form::new(&sn, &HashMap::new());
        for c in "abc".chars() {
            form.key(key(KeyCode::Char(c)), &sn);
        }
        assert!(matches!(form.key(key(KeyCode::Enter), &sn), KeyResult::Continue));
        assert!(form.error.is_some());
    }

    #[test]
    fn esc_and_ctrl_c_cancel() {
        let sn = snippet("#!/bin/sh\n# @param name - n\necho $1\n");
        let mut form = Form::new(&sn, &HashMap::new());
        assert!(matches!(form.key(key(KeyCode::Esc), &sn), KeyResult::Back));
        let quit = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert!(matches!(form.key(quit, &sn), KeyResult::Quit));
    }
}
