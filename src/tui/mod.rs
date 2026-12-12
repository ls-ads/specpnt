//! The viewer: the spec for a person to read and, when needed, change by
//! hand. (VIEW-001)
//!
//! It follows the database live, without re-reading unasked: a change an agent makes over MCP, or a
//! `git pull` that brings in revisions, shows within a couple of seconds.
//! Every change made here goes through `spec` with actor `tui`, exactly as
//! the CLI's do, so it is validated, versioned, written out and committed
//! the same way. Long text is edited in the person's own editor. (VIEW-002)

pub mod editor;
pub mod form;
pub mod theme;

use std::time::Duration;

use anyhow::{Result, anyhow};
use ratatui::{
    Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    layout::{Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Wrap},
};
use serde_json::{Map, Value, json};

use crate::{
    model::*,
    render,
    spec::{Snapshot, Spec, short},
    store::Revision,
    time, tools,
};
use theme::Theme;

const VIEWS: [&str; 6] = ["Requirements", "Decisions", "Roadmap", "Documents", "Areas", "History"];
const AREAS_VIEW: usize = 4;
const HISTORY_VIEW: usize = 5;
const STATUS_FILTERS: [&str; 6] = ["all", "open", "proposed", "accepted", "built", "dropped"];
const DECISION_FILTERS: [&str; 6] = ["all", "open", "proposed", "accepted", "superseded", "answered"];

#[derive(Clone, Debug, PartialEq)]
enum Purpose {
    Built(String),
    Drop(String),
    Revert(String),
    DeleteDocument(String),
    Message,
    Push,
}

#[derive(Clone, Debug, PartialEq)]
enum Mode {
    Normal,
    Search(String),
    Input {
        prompt: String,
        text: String,
        purpose: Purpose,
    },
    Confirm {
        prompt: String,
        purpose: Purpose,
    },
    Help,
    /// A list to read, such as what check found; any key closes it.
    Report {
        title: String,
        lines: Vec<(String, bool)>,
    },
}

#[derive(Clone, Debug, PartialEq)]
enum Edit {
    AddRequirement(String),
    Requirement(String),
    AddDecision,
    Decision(String),
    AddMilestone,
    Milestone(String),
    AddDocument,
    Document(String),
    AddArea,
    Area(String),
    Project,
}

struct App {
    view: usize,
    tables: [TableState; 6],
    snapshot: Snapshot,
    history: Vec<Revision>,
    seq: i64,
    status_filter: usize,
    decision_filter: usize,
    area_filter: Option<usize>,
    query: String,
    mode: Mode,
    note: Option<(String, bool)>,
    scroll: u16,
    pending: Option<Edit>,
    /// A count typed before a motion: `5j`, `12gg`, `3gt`.
    count: Option<usize>,
    /// `g` was pressed and waits for its second key.
    g: bool,
    /// Tab moves focus to the detail pane, where motions scroll.
    detail_focus: bool,
    /// The message for the next change, set with `m`.
    message: String,
    /// Ctrl-l asked for the screen to be drawn afresh.
    redraw: bool,
    /// Sizes from the last draw, for half pages and G in the detail.
    list_height: usize,
    detail_len: usize,
}

impl App {
    fn new(spec: &Spec) -> Result<App> {
        let mut app = App {
            view: 0,
            tables: Default::default(),
            snapshot: Snapshot::default(),
            history: Vec::new(),
            seq: -1,
            status_filter: 1,
            decision_filter: 0,
            area_filter: None,
            query: String::new(),
            mode: Mode::Normal,
            note: None,
            scroll: 0,
            pending: None,
            count: None,
            g: false,
            detail_focus: false,
            message: String::new(),
            redraw: false,
            list_height: 10,
            detail_len: 0,
        };
        app.reload(spec)?;
        Ok(app)
    }

    fn reload(&mut self, spec: &Spec) -> Result<()> {
        self.snapshot = spec.snapshot()?;
        self.history = spec.history(None, None, 1000)?;
        self.seq = spec.store.last_seq()?;
        for view in 0..VIEWS.len() {
            let len = self.len(view);
            let table = &mut self.tables[view];
            table.select(if len == 0 {
                None
            } else {
                Some(table.selected().unwrap_or(0).min(len - 1))
            });
        }
        Ok(())
    }

    fn matches_query(&self, texts: &[&str]) -> bool {
        self.query.is_empty() || {
            let q = self.query.to_lowercase();
            texts.iter().any(|t| t.to_lowercase().contains(&q))
        }
    }

    fn requirements(&self) -> Vec<&Requirement> {
        let area = self
            .area_filter
            .and_then(|i| self.snapshot.areas.get(i))
            .map(|a| a.code.as_str());
        self.snapshot
            .requirements
            .iter()
            .filter(|r| match STATUS_FILTERS[self.status_filter] {
                "all" => true,
                "open" => r.is_open(),
                name => r.status.name() == name,
            })
            .filter(|r| area.is_none_or(|a| a == r.area))
            .collect()
    }

    fn decisions(&self) -> Vec<&Decision> {
        self.snapshot
            .decisions
            .iter()
            .filter(|d| self.decision_filter == 0 || d.status.name() == DECISION_FILTERS[self.decision_filter])
            .collect()
    }

    fn documents(&self) -> Vec<&Document> {
        self.snapshot.documents.iter().collect()
    }

    fn revisions(&self) -> Vec<&Revision> {
        self.history.iter().collect()
    }

    fn len(&self, view: usize) -> usize {
        match view {
            0 => self.requirements().len(),
            1 => self.decisions().len(),
            2 => self.snapshot.milestones.len(),
            3 => self.documents().len(),
            AREAS_VIEW => self.snapshot.areas.len(),
            _ => self.revisions().len(),
        }
    }

    /// The rows of this view that the find query matches, in order.
    fn matching(&self) -> Vec<usize> {
        if self.query.is_empty() {
            return Vec::new();
        }
        let hits: Vec<bool> = match self.view {
            0 => self
                .requirements()
                .iter()
                .map(|r| self.matches_query(&[&r.id, &r.statement, &r.why, &r.note]))
                .collect(),
            1 => self
                .decisions()
                .iter()
                .map(|d| self.matches_query(&[&d.id, &d.title, &d.body]))
                .collect(),
            2 => self
                .snapshot
                .milestones
                .iter()
                .map(|m| self.matches_query(&[&m.id, &m.title, &m.goal, &m.body]))
                .collect(),
            3 => self
                .documents()
                .iter()
                .map(|d| self.matches_query(&[&d.slug, &d.title, &d.body]))
                .collect(),
            AREAS_VIEW => self
                .snapshot
                .areas
                .iter()
                .map(|a| self.matches_query(&[&a.code, &a.title, &a.about]))
                .collect(),
            _ => self
                .revisions()
                .iter()
                .map(|r| self.matches_query(&[&r.key, &r.message, &r.actor, &r.kind]))
                .collect(),
        };
        hits.iter()
            .enumerate()
            .filter(|(_, hit)| **hit)
            .map(|(i, _)| i)
            .collect()
    }

    /// Move to the next (or previous) row the query matches, from `from`,
    /// wrapping round; `n` and `N`.
    fn find(&mut self, from: usize, forward: bool) {
        let rows = self.matching();
        let found = if forward {
            rows.iter().find(|&&i| i >= from).or(rows.first())
        } else {
            rows.iter().rev().find(|&&i| i <= from).or(rows.last())
        };
        match found.copied() {
            Some(i) => {
                self.tables[self.view].select(Some(i));
                self.scroll = 0;
            }
            None if !self.query.is_empty() => self.warn(format!("nothing here matches “{}”", self.query)),
            None => {}
        }
    }

    /// Select row `i` of this view, kept within the list.
    fn select(&mut self, i: usize) {
        let len = self.len(self.view);
        if len > 0 {
            self.tables[self.view].select(Some(i.min(len - 1)));
            self.scroll = 0;
        }
    }

    fn selected(&self) -> Option<usize> {
        self.tables[self.view].selected()
    }

    fn selected_requirement(&self) -> Option<&Requirement> {
        self.selected().and_then(|i| self.requirements().get(i).copied())
    }

    fn selected_decision(&self) -> Option<&Decision> {
        self.selected().and_then(|i| self.decisions().get(i).copied())
    }

    fn selected_milestone(&self) -> Option<&Milestone> {
        self.selected().and_then(|i| self.snapshot.milestones.get(i))
    }

    fn selected_document(&self) -> Option<&Document> {
        self.selected().and_then(|i| self.documents().get(i).copied())
    }

    fn selected_area(&self) -> Option<&Area> {
        self.selected().and_then(|i| self.snapshot.areas.get(i))
    }

    fn selected_revision(&self) -> Option<&Revision> {
        self.selected().and_then(|i| self.revisions().get(i).copied())
    }

    /// The kind and key of what is selected, for undo.
    fn selected_item(&self) -> Option<(&'static str, String)> {
        match self.view {
            0 => self.selected_requirement().map(|r| (REQUIREMENT, r.id.clone())),
            1 => self.selected_decision().map(|d| (DECISION, d.id.clone())),
            2 => self.selected_milestone().map(|m| (MILESTONE, m.id.clone())),
            3 => self.selected_document().map(|d| (DOCUMENT, d.slug.clone())),
            AREAS_VIEW => self.selected_area().map(|a| (AREA, a.code.clone())),
            _ => None,
        }
    }

    fn switch(&mut self, view: usize) {
        self.view = view;
        self.scroll = 0;
        self.detail_focus = false;
    }

    fn tell(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), false));
    }

    fn warn(&mut self, text: impl Into<String>) {
        self.note = Some((text.into(), true));
    }
}

pub fn run(spec: &mut Spec) -> Result<()> {
    let (theme, problem) = theme::load();
    let mut app = App::new(spec)?;
    if let Some(problem) = problem {
        app.warn(problem);
    }
    let mut terminal = ratatui::init();
    // Two cheap counters say when to read again (convention 11.5): the
    // database's last sequence number, which moves when anything writes it,
    // and the journal file's size and time, which move when a `git pull`
    // brings in revisions. The journal is read only when they change.
    let journal = spec.home.journal_path();
    let stamp = |path: &std::path::Path| std::fs::metadata(path).ok().map(|m| (m.len(), m.modified().ok()));
    let mut journal_seen = stamp(&journal);
    let result = (|| -> Result<()> {
        loop {
            let now = stamp(&journal);
            if now != journal_seen {
                journal_seen = now;
                match spec.refresh() {
                    Ok(0) => {}
                    Ok(n) => app.tell(format!("took in {n} revisions from the journal")),
                    Err(error) => app.warn(format!("{error:#}")),
                }
            }
            if spec.store.last_seq()? != app.seq {
                app.reload(spec)?;
            }
            if std::mem::take(&mut app.redraw) {
                terminal.clear()?;
            }
            terminal.draw(|frame| draw(frame, &mut app, &theme))?;
            if let Some(edit) = app.pending.take() {
                ratatui::restore();
                let message = std::mem::take(&mut app.message);
                let result = run_edit(spec, &edit, &message);
                terminal = ratatui::init();
                match result {
                    Ok(Some(text)) => app.tell(text),
                    Ok(None) => app.tell("nothing changed"),
                    Err(error) => app.warn(format!("{error:#}")),
                }
                app.reload(spec)?;
                continue;
            }
            if !event::poll(Duration::from_millis(400))? {
                continue;
            }
            let Event::Key(key) = event::read()? else { continue };
            if key.kind != KeyEventKind::Press {
                continue;
            }
            if !handle(&mut app, spec, key)? {
                return Ok(());
            }
        }
    })();
    ratatui::restore();
    result
}

/// Run a tool as a change by the person at the viewer, and say what came of it.
fn act(app: &mut App, spec: &mut Spec, name: &str, args: Value) {
    let message = std::mem::take(&mut app.message);
    match spec.change(&message, |spec| tools::call(spec, name, &args)) {
        Ok((_, outcome)) => {
            let mut text = if outcome.changes.is_empty() {
                "nothing changed".to_string()
            } else {
                outcome.changes.join("; ")
            };
            if let Some(commit) = &outcome.commit {
                text.push_str(&format!(" · committed {commit}"));
            }
            if let Some(note) = outcome.notes.first() {
                app.warn(format!("{text} · {note}"));
            } else {
                app.tell(text);
            }
        }
        Err(error) => app.warn(format!("{error:#}")),
    }
    if let Err(error) = app.reload(spec) {
        app.warn(format!("{error:#}"));
    }
}

/// Handle a key. False means quit.
fn handle(app: &mut App, spec: &mut Spec, key: KeyEvent) -> Result<bool> {
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return Ok(false);
    }
    match app.mode.clone() {
        Mode::Help | Mode::Report { .. } => app.mode = Mode::Normal,
        Mode::Search(mut text) => match key.code {
            KeyCode::Esc => {
                app.query.clear();
                app.mode = Mode::Normal;
            }
            KeyCode::Enter => app.mode = Mode::Normal,
            KeyCode::Backspace => {
                text.pop();
                app.query = text.clone();
                app.mode = Mode::Search(text);
            }
            KeyCode::Char(c) => {
                text.push(c);
                app.query = text.clone();
                app.mode = Mode::Search(text);
                // Find as you type, from the row you were on.
                let from = app.selected().unwrap_or(0);
                app.find(from, true);
            }
            _ => {}
        },
        Mode::Input {
            prompt,
            mut text,
            purpose,
        } => match key.code {
            KeyCode::Esc => app.mode = Mode::Normal,
            KeyCode::Enter => {
                app.mode = Mode::Normal;
                match purpose {
                    Purpose::Built(id) => act(app, spec, "build", json!({"ids": [id], "note": text})),
                    Purpose::Drop(id) => act(app, spec, "drop", json!({"ids": [id], "reason": text})),
                    Purpose::Message => {
                        app.message = text.trim().to_string();
                        if app.message.is_empty() {
                            app.tell("no message: the next change says what it did");
                        } else {
                            app.tell("the next change carries this message");
                        }
                    }
                    _ => {}
                }
            }
            KeyCode::Backspace => {
                text.pop();
                app.mode = Mode::Input { prompt, text, purpose };
            }
            KeyCode::Char(c) => {
                text.push(c);
                app.mode = Mode::Input { prompt, text, purpose };
            }
            _ => {}
        },
        Mode::Confirm { purpose, .. } => {
            app.mode = Mode::Normal;
            if matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y')) {
                match purpose {
                    Purpose::Revert(revision) => act(app, spec, "revert", json!({"revision": revision})),
                    Purpose::DeleteDocument(slug) => act(app, spec, "remove_document", json!({"slug": slug})),
                    Purpose::Push => sync(app, spec, true),
                    _ => {}
                }
            } else {
                app.tell("left as it was");
            }
        }
        Mode::Normal => return normal_key(app, spec, key),
    }
    Ok(true)
}

/// Commit the spec's files now, and push them when asked: the `sync`
/// operation, as the CLI and MCP run it (convention 11.6).
fn sync(app: &mut App, spec: &mut Spec, push: bool) {
    let message = std::mem::take(&mut app.message);
    let mut args = json!({"push": push});
    if !message.is_empty() {
        args["message"] = json!(message);
    }
    match tools::run(spec, "sync", &args) {
        Ok(value) => {
            let commit = value["changed"]["commit"].as_str().map(str::to_string);
            let pushed = value["result"]["pushed"].as_bool().unwrap_or(false);
            let mut text = match commit {
                Some(commit) => format!("committed {commit}"),
                None => "nothing to commit".to_string(),
            };
            if pushed {
                text.push_str(" · pushed");
            }
            app.tell(text);
        }
        Err(error) => app.warn(format!("{error:#}")),
    }
}

/// Run `check` and show what it found.
fn check(app: &mut App, spec: &mut Spec) {
    match tools::call(spec, "check", &json!({})) {
        Ok(value) => {
            let findings = value["findings"].as_array().cloned().unwrap_or_default();
            if findings.is_empty() {
                app.tell("check: nothing to report");
                return;
            }
            let lines = findings
                .iter()
                .map(|f| {
                    let level = f["level"].as_str().unwrap_or("");
                    let text = format!(
                        "{level:<8} {:<10} {}",
                        f["key"].as_str().unwrap_or(""),
                        f["message"].as_str().unwrap_or("")
                    );
                    (text, level == "error")
                })
                .collect();
            app.mode = Mode::Report {
                title: format!("Check · {} errors", value["errors"]),
                lines,
            };
        }
        Err(error) => app.warn(format!("{error:#}")),
    }
}

/// The keys of the normal mode: the family's (convention 11.3 and 11.4)
/// and this viewer's own.
fn normal_key(app: &mut App, spec: &mut Spec, key: KeyEvent) -> Result<bool> {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    app.note = None;
    let count = app.count.take();
    let n = count.unwrap_or(1);
    let at = app.selected().unwrap_or(0);

    // The second key of `gg`, `gt` and `gT`, with any count typed before g.
    if std::mem::take(&mut app.g) {
        match key.code {
            KeyCode::Char('g') if app.detail_focus => app.scroll = 0,
            KeyCode::Char('g') => app.select(count.map_or(0, |c| c - 1)),
            KeyCode::Char('t') => match count {
                Some(c) if c <= VIEWS.len() => app.switch(c - 1),
                Some(_) => app.warn(format!("there are {} views", VIEWS.len())),
                None => app.switch((app.view + 1) % VIEWS.len()),
            },
            KeyCode::Char('T') => app.switch((app.view + VIEWS.len() * n - n) % VIEWS.len()),
            _ => {}
        }
        return Ok(true);
    }

    match key.code {
        KeyCode::Char(c @ '1'..='9') if !control => {
            app.count = Some(count.unwrap_or(0) * 10 + usize::from(c as u8 - b'0'));
        }
        // 0 extends a count; alone it is a motion, to the top.
        KeyCode::Char('0') if count.is_some() => app.count = count.map(|c| c * 10),
        KeyCode::Char('0') => app.select(0),
        KeyCode::Char('g') => {
            app.g = true;
            app.count = count;
        }
        KeyCode::Char('q') => return Ok(false),
        KeyCode::Esc => app.query.clear(),
        KeyCode::Char('?') => app.mode = Mode::Help,
        KeyCode::Tab | KeyCode::BackTab => app.detail_focus = !app.detail_focus,
        KeyCode::Char('l') if control => {
            match spec.refresh() {
                Ok(0) => app.tell("read again"),
                Ok(n) => app.tell(format!("read again; {n} revisions came in from the journal")),
                Err(error) => app.warn(format!("{error:#}")),
            }
            app.reload(spec)?;
            app.redraw = true;
        }
        KeyCode::Char('d') if control => {
            let half = app.list_height.max(2) / 2;
            if app.detail_focus {
                app.scroll = app.scroll.saturating_add(half as u16);
            } else {
                app.select(at + half);
            }
        }
        KeyCode::Char('u') if control => {
            let half = app.list_height.max(2) / 2;
            if app.detail_focus {
                app.scroll = app.scroll.saturating_sub(half as u16);
            } else {
                app.select(at.saturating_sub(half));
            }
        }
        KeyCode::Char('J') | KeyCode::PageDown => app.scroll = app.scroll.saturating_add(3 * n as u16),
        KeyCode::Char('K') | KeyCode::PageUp => app.scroll = app.scroll.saturating_sub(3 * n as u16),
        KeyCode::Down | KeyCode::Char('j') if app.detail_focus => app.scroll = app.scroll.saturating_add(n as u16),
        KeyCode::Up | KeyCode::Char('k') if app.detail_focus => app.scroll = app.scroll.saturating_sub(n as u16),
        KeyCode::Down | KeyCode::Char('j') => app.select(at + n),
        KeyCode::Up | KeyCode::Char('k') => app.select(at.saturating_sub(n)),
        KeyCode::Home => app.select(0),
        KeyCode::Char('G') if app.detail_focus => {
            app.scroll = app.detail_len.saturating_sub(app.list_height).min(u16::MAX as usize) as u16;
        }
        KeyCode::Char('G') | KeyCode::End => app.select(count.map_or(usize::MAX, |c| c - 1)),
        KeyCode::Char('/') => app.mode = Mode::Search(String::new()),
        KeyCode::Char('n') => app.find(at + 1, true),
        KeyCode::Char('N') => app.find(at.saturating_sub(1), false),
        KeyCode::Char('f') if app.view == 0 => {
            app.status_filter = (app.status_filter + 1) % STATUS_FILTERS.len();
            app.tables[0].select(Some(0));
        }
        KeyCode::Char('f') if app.view == 1 => {
            app.decision_filter = (app.decision_filter + 1) % DECISION_FILTERS.len();
            app.tables[1].select(Some(0));
        }
        KeyCode::Char(c @ ('[' | ']')) if app.view == 0 => {
            let n = app.snapshot.areas.len();
            if n > 0 {
                // None, then each area in turn, then None again.
                let position = app.area_filter.map_or(0, |i| i + 1);
                let next = if c == ']' {
                    (position + 1) % (n + 1)
                } else {
                    (position + n) % (n + 1)
                };
                app.area_filter = next.checked_sub(1);
                app.tables[0].select(Some(0));
            }
        }
        KeyCode::Char('s') => sync(app, spec, false),
        KeyCode::Char('S') => {
            app.mode = Mode::Confirm {
                prompt: "commit the spec's files and push them to its remote? y/n".into(),
                purpose: Purpose::Push,
            }
        }
        KeyCode::Char('c') => check(app, spec),
        KeyCode::Char('m') => {
            app.mode = Mode::Input {
                prompt: "message for the next change: ".into(),
                text: app.message.clone(),
                purpose: Purpose::Message,
            }
        }
        KeyCode::Char('E') => app.pending = Some(Edit::Project),
        KeyCode::Char('a') => {
            app.pending = Some(match app.view {
                0 => Edit::AddRequirement(
                    app.selected_requirement()
                        .map(|r| r.area.clone())
                        .or_else(|| app.snapshot.areas.first().map(|a| a.code.clone()))
                        .unwrap_or_default(),
                ),
                1 => Edit::AddDecision,
                2 => Edit::AddMilestone,
                3 => Edit::AddDocument,
                AREAS_VIEW => Edit::AddArea,
                _ => return Ok(true),
            })
        }
        KeyCode::Char('e') | KeyCode::Enter if app.view < HISTORY_VIEW => {
            app.pending = match app.view {
                0 => app.selected_requirement().map(|r| Edit::Requirement(r.id.clone())),
                1 => app.selected_decision().map(|d| Edit::Decision(d.id.clone())),
                2 => app.selected_milestone().map(|m| Edit::Milestone(m.id.clone())),
                3 => app.selected_document().map(|d| Edit::Document(d.slug.clone())),
                _ => app.selected_area().map(|a| Edit::Area(a.code.clone())),
            }
        }
        KeyCode::Char('A') => match app.view {
            0 => {
                if let Some(id) = app.selected_requirement().map(|r| r.id.clone()) {
                    act(app, spec, "accept", json!({"ids": [id]}));
                }
            }
            1 => {
                if let Some(id) = app.selected_decision().map(|d| d.id.clone()) {
                    act(app, spec, "accept", json!({"ids": [id]}));
                }
            }
            _ => {}
        },
        KeyCode::Char('P') if app.view == 0 => {
            if let Some(id) = app.selected_requirement().map(|r| r.id.clone()) {
                act(app, spec, "propose", json!({"ids": [id]}));
            }
        }
        KeyCode::Char('B') if app.view == 0 => {
            if let Some(r) = app.selected_requirement() {
                app.mode = Mode::Input {
                    prompt: format!("{} built — what proves it: ", r.id),
                    text: r.note.clone(),
                    purpose: Purpose::Built(r.id.clone()),
                };
            }
        }
        KeyCode::Char('D') if app.view == 0 => {
            if let Some(r) = app.selected_requirement() {
                app.mode = Mode::Input {
                    prompt: format!("drop {} — why: ", r.id),
                    text: String::new(),
                    purpose: Purpose::Drop(r.id.clone()),
                };
            }
        }
        KeyCode::Char('p') if app.view == 0 => {
            if let Some(r) = app.selected_requirement() {
                let args = json!({"id": r.id, "priority": r.priority.next().name()});
                act(app, spec, "edit_requirement", args);
            }
        }
        KeyCode::Char('x') if app.view == 3 => {
            if let Some(d) = app.selected_document() {
                app.mode = Mode::Confirm {
                    prompt: format!("remove {}? (its history stays) y/n", render::path_of(&d.slug)),
                    purpose: Purpose::DeleteDocument(d.slug.clone()),
                };
            }
        }
        KeyCode::Char('u') => {
            let target = if app.view == HISTORY_VIEW {
                app.selected_revision().cloned()
            } else {
                app.selected_item()
                    .and_then(|(kind, key)| app.history.iter().find(|r| r.kind == kind && r.key == key).cloned())
            };
            match target {
                Some(r) => {
                    app.mode = Mode::Confirm {
                        prompt: format!("undo {} ({} {} by {})? y/n", short(&r.id), r.op, r.key, r.actor),
                        purpose: Purpose::Revert(r.id.clone()),
                    }
                }
                None => app.tell("nothing to undo here"),
            }
        }
        _ => {}
    }
    Ok(true)
}

fn yes_no(value: bool) -> String {
    if value { "yes" } else { "no" }.into()
}

fn field(form: &form::Form, key: &str) -> Option<String> {
    form.fields.get(key).cloned()
}

fn section(form: &form::Form, key: &str) -> Option<String> {
    form.sections.get(key).cloned()
}

/// Put what changed into `args`: a field the person left as it was is not sent.
fn changed(args: &mut Map<String, Value>, key: &str, before: &str, after: Option<String>) {
    if let Some(after) = after
        && after.trim() != before.trim()
    {
        args.insert(key.into(), json!(after));
    }
}

/// A form's short fields or its sections, in order.
type Fields = Vec<(&'static str, String)>;

/// Open the person's editor on a form for `edit`, then apply what they saved.
fn run_edit(spec: &mut Spec, edit: &Edit, message: &str) -> Result<Option<String>> {
    let snapshot = spec.snapshot()?;
    let (heading, fields, sections): (String, Fields, Fields) = match edit {
        Edit::AddRequirement(area) => (
            "a new requirement: one testable sentence".into(),
            vec![
                ("area", area.clone()),
                ("statement", String::new()),
                ("priority", "must".into()),
                (
                    "milestone",
                    snapshot
                        .milestones
                        .iter()
                        .find(|m| m.status == MilestoneStatus::Current)
                        .map(|m| m.id.clone())
                        .unwrap_or_default(),
                ),
                ("placement", String::new()),
                ("said", "no".into()),
            ],
            vec![
                ("why", String::new()),
                ("detail", String::new()),
                ("note", String::new()),
            ],
        ),
        Edit::Requirement(id) => {
            let r = snapshot.requirement(id).ok_or_else(|| anyhow!("{id} is gone"))?;
            (
                format!("{} ({})", r.id, r.status.name()),
                vec![
                    ("statement", r.statement.clone()),
                    ("priority", r.priority.name().into()),
                    ("milestone", r.milestone.clone()),
                    ("placement", r.placement.clone()),
                    ("said", yes_no(r.said)),
                    ("paraphrased", yes_no(r.paraphrased)),
                ],
                vec![
                    ("why", r.why.clone()),
                    ("detail", r.detail.clone()),
                    ("words", r.words.clone()),
                    ("note", r.note.clone()),
                ],
            )
        }
        Edit::AddDecision => (
            "a new decision (question: yes for an open question)".into(),
            vec![
                ("title", String::new()),
                ("question", "no".into()),
                ("supersedes", String::new()),
            ],
            vec![("body", String::new())],
        ),
        Edit::Decision(id) => {
            let d = snapshot.decision(id).ok_or_else(|| anyhow!("{id} is gone"))?;
            (
                format!("{} ({})", d.id, d.status.name()),
                vec![("title", d.title.clone())],
                vec![("body", d.body.clone())],
            )
        }
        Edit::AddMilestone => (
            "a new milestone".into(),
            vec![
                ("id", format!("M{}", snapshot.milestones.len())),
                ("title", String::new()),
                ("status", "planned".into()),
            ],
            vec![
                ("goal", String::new()),
                ("body", String::new()),
                ("evidence", String::new()),
            ],
        ),
        Edit::Milestone(id) => {
            let m = snapshot.milestone(id).ok_or_else(|| anyhow!("{id} is gone"))?;
            (
                m.id.clone(),
                vec![
                    ("title", m.title.clone()),
                    ("status", m.status.name().into()),
                    ("position", m.position.to_string()),
                ],
                vec![
                    ("goal", m.goal.clone()),
                    ("body", m.body.clone()),
                    ("evidence", m.evidence.clone()),
                ],
            )
        }
        Edit::AddDocument => (
            "a new document (slug: lowercase words, folders with /)".into(),
            vec![
                ("slug", String::new()),
                ("title", String::new()),
                ("position", String::new()),
                ("when", String::new()),
            ],
            vec![("body", String::new())],
        ),
        Edit::Document(slug) => {
            let d = snapshot.document(slug).ok_or_else(|| anyhow!("`{slug}` is gone"))?;
            (
                render::path_of(&d.slug),
                vec![
                    ("title", d.title.clone()),
                    ("position", d.position.map(|p| p.to_string()).unwrap_or_default()),
                    ("when", d.when.clone()),
                ],
                vec![("body", d.body.clone())],
            )
        }
        Edit::AddArea => (
            "a new area (code: capitals, used in its requirements' IDs)".into(),
            vec![
                ("code", String::new()),
                ("title", String::new()),
                ("position", String::new()),
            ],
            vec![("about", String::new())],
        ),
        Edit::Area(code) => {
            let a = snapshot.area(code).ok_or_else(|| anyhow!("{code} is gone"))?;
            (
                format!("area {}", a.code),
                vec![("title", a.title.clone()), ("position", a.position.to_string())],
                vec![("about", a.about.clone())],
            )
        }
        Edit::Project => (
            "the project".into(),
            vec![
                ("name", snapshot.project.name.clone()),
                ("owner", snapshot.project.owner.clone()),
            ],
            vec![],
        ),
    };
    let template = form::write(&heading, &fields, &sections);
    let saved = match editor::edit(&template, ".md") {
        editor::Outcome::Saved(text) => text,
        editor::Outcome::SavedThenFailed { text, error } => {
            return Err(anyhow!("{error}; what was saved is not applied:\n{text}"));
        }
        editor::Outcome::Failed(error) => return Err(anyhow!(error)),
    };
    if saved.replace('\r', "") == template {
        return Ok(None);
    }
    let f = form::parse(&saved)?;
    let flag = |key: &str| field(&f, key).map(|v| matches!(v.to_lowercase().as_str(), "yes" | "y" | "true"));
    let (name, args): (&str, Map<String, Value>) = match edit {
        Edit::AddRequirement(_) => {
            let mut args = Map::new();
            for key in ["area", "statement", "priority", "milestone", "placement"] {
                if let Some(v) = field(&f, key).filter(|v| !v.is_empty()) {
                    args.insert(key.into(), json!(v));
                }
            }
            for key in ["why", "detail", "note"] {
                if let Some(v) = section(&f, key).filter(|v| !v.is_empty()) {
                    args.insert(key.into(), json!(v));
                }
            }
            if flag("said") == Some(true) {
                args.insert("said".into(), json!(true));
            }
            ("add_requirement", args)
        }
        Edit::Requirement(id) => {
            let r = snapshot.requirement(id).ok_or_else(|| anyhow!("{id} is gone"))?;
            let mut args = Map::new();
            args.insert("id".into(), json!(id));
            args.insert("expect_version".into(), json!(spec.version(REQUIREMENT, id)?));
            changed(&mut args, "statement", &r.statement, field(&f, "statement"));
            changed(&mut args, "priority", r.priority.name(), field(&f, "priority"));
            changed(&mut args, "milestone", &r.milestone, field(&f, "milestone"));
            changed(&mut args, "why", &r.why, section(&f, "why"));
            changed(&mut args, "note", &r.note, section(&f, "note"));
            changed(&mut args, "placement", &r.placement, field(&f, "placement"));
            changed(&mut args, "detail", &r.detail, section(&f, "detail"));
            changed(&mut args, "words", &r.words, section(&f, "words"));
            if let Some(said) = flag("said")
                && said != r.said
            {
                args.insert("said".into(), json!(said));
            }
            if let Some(paraphrased) = flag("paraphrased")
                && paraphrased != r.paraphrased
            {
                args.insert("paraphrased".into(), json!(paraphrased));
            }
            ("edit_requirement", args)
        }
        Edit::AddDecision => {
            let mut args = Map::new();
            args.insert("title".into(), json!(field(&f, "title").unwrap_or_default()));
            if let Some(body) = section(&f, "body").filter(|b| !b.is_empty()) {
                args.insert("body".into(), json!(body));
            }
            if flag("question") == Some(true) {
                args.insert("question".into(), json!(true));
            }
            if let Some(s) = field(&f, "supersedes").filter(|s| !s.is_empty()) {
                args.insert("supersedes".into(), json!(s));
            }
            ("add_decision", args)
        }
        Edit::Decision(id) => {
            let d = snapshot.decision(id).ok_or_else(|| anyhow!("{id} is gone"))?;
            let mut args = Map::new();
            args.insert("id".into(), json!(id));
            changed(&mut args, "title", &d.title, field(&f, "title"));
            changed(&mut args, "body", &d.body, section(&f, "body"));
            ("edit_decision", args)
        }
        Edit::AddMilestone | Edit::Milestone(_) => {
            let id = match edit {
                Edit::Milestone(id) => id.clone(),
                _ => field(&f, "id").unwrap_or_default(),
            };
            let existing = snapshot.milestone(&id).cloned().unwrap_or_default();
            let mut args = Map::new();
            args.insert("id".into(), json!(id));
            changed(&mut args, "title", &existing.title, field(&f, "title"));
            changed(&mut args, "status", existing.status.name(), field(&f, "status"));
            changed(&mut args, "goal", &existing.goal, section(&f, "goal"));
            changed(&mut args, "body", &existing.body, section(&f, "body"));
            changed(&mut args, "evidence", &existing.evidence, section(&f, "evidence"));
            if let Some(position) = field(&f, "position").and_then(|p| p.parse::<i64>().ok())
                && position != existing.position
            {
                args.insert("position".into(), json!(position));
            }
            ("set_milestone", args)
        }
        Edit::AddDocument | Edit::Document(_) => {
            let slug = match edit {
                Edit::Document(slug) => slug.clone(),
                _ => field(&f, "slug").unwrap_or_default(),
            };
            let existing = snapshot.document(&slug).cloned().unwrap_or_default();
            let mut args = Map::new();
            args.insert("slug".into(), json!(slug));
            changed(&mut args, "title", &existing.title, field(&f, "title"));
            changed(&mut args, "when", &existing.when, field(&f, "when"));
            changed(&mut args, "body", &existing.body, section(&f, "body"));
            let order = field(&f, "position").unwrap_or_default();
            let position = order.trim().parse::<i64>().ok();
            if position != existing.position && (position.is_some() || order.trim().is_empty()) {
                args.insert("position".into(), json!(position));
            }
            if matches!(edit, Edit::Document(_)) {
                args.insert("expect_version".into(), json!(spec.version(DOCUMENT, &slug)?));
            }
            ("set_document", args)
        }
        Edit::AddArea | Edit::Area(_) => {
            let existing = match edit {
                Edit::Area(code) => snapshot.area(code).cloned(),
                _ => None,
            };
            let mut args = Map::new();
            let code = match &existing {
                Some(a) => a.code.clone(),
                None => field(&f, "code").unwrap_or_default(),
            };
            args.insert("code".into(), json!(code));
            let before = existing.clone().unwrap_or_default();
            changed(&mut args, "title", &before.title, field(&f, "title"));
            changed(&mut args, "about", &before.about, section(&f, "about"));
            if let Some(position) = field(&f, "position").and_then(|p| p.trim().parse::<i64>().ok())
                && (existing.is_none() || position != before.position)
            {
                args.insert("position".into(), json!(position));
            }
            (if existing.is_some() { "edit_area" } else { "add_area" }, args)
        }
        Edit::Project => {
            let mut args = Map::new();
            changed(&mut args, "name", &snapshot.project.name, field(&f, "name"));
            changed(&mut args, "owner", &snapshot.project.owner, field(&f, "owner"));
            ("set_project", args)
        }
    };
    let (_, outcome) = spec.change(message, |spec| tools::call(spec, name, &Value::Object(args)))?;
    if outcome.changes.is_empty() {
        return Ok(None);
    }
    let mut text = outcome.changes.join("; ");
    if let Some(commit) = outcome.commit {
        text.push_str(&format!(" · committed {commit}"));
    }
    Ok(Some(text))
}

fn status_color(theme: &Theme, status: Status) -> Color {
    match status {
        Status::Proposed => theme.peach,
        Status::Accepted => theme.blue,
        Status::Built => theme.green,
        Status::Dropped => theme.overlay,
    }
}

fn decision_color(theme: &Theme, status: DecisionStatus) -> Color {
    match status {
        DecisionStatus::Open => theme.mauve,
        DecisionStatus::Proposed => theme.peach,
        DecisionStatus::Accepted => theme.green,
        DecisionStatus::Superseded => theme.overlay,
        DecisionStatus::Answered => theme.teal,
    }
}

fn draw(frame: &mut Frame, app: &mut App, theme: &Theme) {
    let [head, body, foot] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(5), Constraint::Length(1)]).areas(frame.area());

    let mut tabs = vec![
        Span::styled(" specpnt ", theme.badge(theme.mauve)),
        Span::raw(" "),
        Span::styled(app.snapshot.project.name.clone(), Style::new().fg(theme.text)),
        Span::raw("   "),
    ];
    for (i, name) in VIEWS.iter().enumerate() {
        let style = if i == app.view {
            Style::new().fg(theme.mauve).add_modifier(Modifier::BOLD)
        } else {
            Style::new().fg(theme.subtext)
        };
        tabs.push(Span::styled(format!("{} {name}", i + 1), style));
        tabs.push(Span::raw("   "));
    }
    frame.render_widget(Line::from(tabs), head);

    let wide = body.width >= 110;
    let [list, detail] = if wide {
        Layout::horizontal([Constraint::Percentage(52), Constraint::Percentage(48)]).areas(body)
    } else {
        Layout::vertical([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(body)
    };
    draw_list(frame, app, theme, list);
    let lines = detail_lines(app, theme);
    app.list_height = usize::from(list.height.saturating_sub(3));
    app.detail_len = lines.len();
    let detail_border = if app.detail_focus { theme.mauve } else { theme.surface2 };
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.scroll, 0))
            .block(
                Block::new()
                    .borders(Borders::ALL)
                    .border_style(Style::new().fg(detail_border))
                    .title("Detail"),
            ),
        detail,
    );

    let footer = match &app.mode {
        Mode::Search(text) => Line::from(vec![
            Span::styled("/", Style::new().fg(theme.mauve)),
            Span::styled(text.clone(), Style::new().fg(theme.text)),
            Span::styled("▏", Style::new().fg(theme.mauve)),
        ]),
        Mode::Input { prompt, text, .. } => Line::from(vec![
            Span::styled(prompt.clone(), Style::new().fg(theme.mauve)),
            Span::styled(text.clone(), Style::new().fg(theme.text)),
            Span::styled("▏", Style::new().fg(theme.mauve)),
        ]),
        Mode::Confirm { prompt, .. } => Line::styled(prompt.clone(), Style::new().fg(theme.peach)),
        _ => match &app.note {
            Some((text, true)) => Line::styled(text.clone(), Style::new().fg(theme.red)),
            Some((text, false)) => Line::styled(text.clone(), Style::new().fg(theme.green)),
            None => {
                // What is waiting: a count, a g, a message for the next change.
                let mut waiting = String::new();
                if let Some(c) = app.count {
                    waiting.push_str(&c.to_string());
                }
                if app.g {
                    waiting.push('g');
                }
                let mut spans = Vec::new();
                if !waiting.is_empty() {
                    spans.push(Span::styled(format!("{waiting}  "), Style::new().fg(theme.mauve)));
                }
                if !app.message.is_empty() {
                    spans.push(Span::styled(
                        format!("next change: “{}”  ", app.message),
                        Style::new().fg(theme.peach),
                    ));
                }
                spans.push(Span::styled(keys_hint(app.view), Style::new().fg(theme.overlay)));
                Line::from(spans)
            }
        },
    };
    frame.render_widget(Paragraph::new(footer), foot);

    match &app.mode {
        Mode::Help => draw_help(frame, theme),
        Mode::Report { title, lines } => draw_report(frame, theme, title, lines),
        _ => {}
    }
}

fn keys_hint(view: usize) -> &'static str {
    match view {
        0 => "gt view  / find  f status  [] area  a add  e edit  A accept  B build  D drop  p priority  u undo  ? keys",
        1 => "gt view  / find  f status  a add  e edit  A accept  u undo  ? keys  q quit",
        2 => "gt view  / find  a add  e edit  u undo  ? keys  q quit",
        3 => "gt view  / find  a add  e edit  x remove  u undo  Tab detail  ? keys  q quit",
        AREAS_VIEW => "gt view  / find  a add  e edit  E project  u undo  ? keys  q quit",
        _ => "gt view  / find  u undo the selected revision  ? keys  q quit",
    }
}

fn draw_list(frame: &mut Frame, app: &mut App, theme: &Theme, area: Rect) {
    let header_style = Style::new().fg(theme.subtext).add_modifier(Modifier::BOLD);
    let mut title = VIEWS[app.view].to_string();
    let (header, widths, rows): (Vec<&str>, Vec<Constraint>, Vec<Row>) = match app.view {
        0 => {
            let area_name = app
                .area_filter
                .and_then(|i| app.snapshot.areas.get(i))
                .map_or("all areas".to_string(), |a| a.code.clone());
            title = format!("Requirements · {} · {area_name}", STATUS_FILTERS[app.status_filter]);
            (
                vec!["ID", "Status", "Priority", "Statement"],
                vec![
                    Constraint::Length(10),
                    Constraint::Length(9),
                    Constraint::Length(10),
                    Constraint::Min(10),
                ],
                app.requirements()
                    .iter()
                    .map(|r| {
                        let at = if r.milestone.is_empty() {
                            r.priority.name().to_string()
                        } else {
                            format!("{}@{}", r.priority.name(), r.milestone)
                        };
                        let said = if r.said { "★ " } else { "" };
                        Row::new(vec![
                            Cell::from(r.id.clone()).style(Style::new().fg(theme.text)),
                            Cell::from(r.status.name()).style(Style::new().fg(status_color(theme, r.status))),
                            Cell::from(at).style(Style::new().fg(theme.subtext)),
                            Cell::from(format!("{said}{}", r.statement)).style(Style::new().fg(
                                if r.status == Status::Dropped {
                                    theme.overlay
                                } else {
                                    theme.text
                                },
                            )),
                        ])
                    })
                    .collect(),
            )
        }
        1 => {
            title = format!("Decisions · {}", DECISION_FILTERS[app.decision_filter]);
            (
                vec!["ID", "Status", "Date", "Title"],
                vec![
                    Constraint::Length(6),
                    Constraint::Length(11),
                    Constraint::Length(11),
                    Constraint::Min(10),
                ],
                app.decisions()
                    .iter()
                    .map(|d| {
                        Row::new(vec![
                            Cell::from(d.id.clone()).style(Style::new().fg(theme.text)),
                            Cell::from(d.status.name()).style(Style::new().fg(decision_color(theme, d.status))),
                            Cell::from(d.date.clone()).style(Style::new().fg(theme.subtext)),
                            Cell::from(d.title.clone()),
                        ])
                    })
                    .collect(),
            )
        }
        2 => (
            vec!["ID", "Status", "Built", "Title"],
            vec![
                Constraint::Length(5),
                Constraint::Length(8),
                Constraint::Length(8),
                Constraint::Min(10),
            ],
            app.snapshot
                .milestones
                .iter()
                .map(|m| {
                    let in_it: Vec<&Requirement> = app
                        .snapshot
                        .requirements
                        .iter()
                        .filter(|r| r.milestone == m.id && r.status != Status::Dropped)
                        .collect();
                    let built = in_it.iter().filter(|r| r.status == Status::Built).count();
                    let color = match m.status {
                        MilestoneStatus::Current => theme.mauve,
                        MilestoneStatus::Done => theme.green,
                        MilestoneStatus::Planned => theme.subtext,
                    };
                    Row::new(vec![
                        Cell::from(m.id.clone()).style(Style::new().fg(theme.text)),
                        Cell::from(m.status.name()).style(Style::new().fg(color)),
                        Cell::from(format!("{built}/{}", in_it.len())).style(Style::new().fg(theme.teal)),
                        Cell::from(m.title.clone()),
                    ])
                })
                .collect(),
        ),
        3 => (
            vec!["#", "File", "Title"],
            vec![Constraint::Length(3), Constraint::Length(26), Constraint::Min(10)],
            app.documents()
                .iter()
                .map(|d| {
                    Row::new(vec![
                        Cell::from(d.position.map_or("·".into(), |p| p.to_string()))
                            .style(Style::new().fg(theme.subtext)),
                        Cell::from(render::path_of(&d.slug)).style(Style::new().fg(theme.text)),
                        Cell::from(d.title.clone()),
                    ])
                })
                .collect(),
        ),
        AREAS_VIEW => (
            vec!["Code", "Built", "Title"],
            vec![Constraint::Length(8), Constraint::Length(8), Constraint::Min(10)],
            app.snapshot
                .areas
                .iter()
                .map(|a| {
                    let in_it: Vec<&Requirement> = app
                        .snapshot
                        .requirements
                        .iter()
                        .filter(|r| r.area == a.code && r.status != Status::Dropped)
                        .collect();
                    let built = in_it.iter().filter(|r| r.status == Status::Built).count();
                    Row::new(vec![
                        Cell::from(a.code.clone()).style(Style::new().fg(theme.text)),
                        Cell::from(format!("{built}/{}", in_it.len())).style(Style::new().fg(theme.teal)),
                        Cell::from(a.title.clone()),
                    ])
                })
                .collect(),
        ),
        _ => (
            vec!["Time", "By", "Change"],
            vec![Constraint::Length(16), Constraint::Length(14), Constraint::Min(10)],
            app.revisions()
                .iter()
                .map(|r| {
                    let color = match r.actor.as_str() {
                        a if a.starts_with("mcp") => theme.mauve,
                        "tui" => theme.teal,
                        _ => theme.blue,
                    };
                    Row::new(vec![
                        Cell::from(time::stamp(r.at)).style(Style::new().fg(theme.subtext)),
                        Cell::from(r.actor.clone()).style(Style::new().fg(color)),
                        Cell::from(r.message.clone()),
                    ])
                })
                .collect(),
        ),
    };
    if !app.query.is_empty() {
        title.push_str(&format!(" · “{}”", app.query));
    }
    let empty = rows.is_empty();
    let border = if app.detail_focus { theme.surface2 } else { theme.mauve };
    let table = Table::new(rows, widths)
        .header(Row::new(header).style(header_style))
        .row_highlight_style(theme.cursor_style(!app.detail_focus))
        .block(
            Block::new()
                .borders(Borders::ALL)
                .border_style(Style::new().fg(border))
                .title(title),
        );
    frame.render_stateful_widget(table, area, &mut app.tables[app.view]);
    if empty {
        let hint = match app.view {
            0 if app.snapshot.areas.is_empty() => "No areas yet: `specpnt area add CODE --title ...`",
            0 => "No requirements here: `a` adds one, `f` changes the filter.",
            1 => "No decisions here: `a` records one.",
            2 => "No milestones yet: `a` adds one.",
            3 => "No documents yet: `a` adds one.",
            AREAS_VIEW => "No areas yet: `a` adds one.",
            _ => "Nothing recorded yet.",
        };
        let inner = Rect {
            x: area.x + 2,
            y: area.y + 2,
            width: area.width.saturating_sub(4),
            height: 1,
        };
        frame.render_widget(Paragraph::new(hint).style(Style::new().fg(theme.overlay)), inner);
    }
}

fn label<'a>(theme: &Theme, name: &'a str, value: String) -> Line<'a> {
    Line::from(vec![
        Span::styled(format!("{name:<10}"), Style::new().fg(theme.subtext)),
        Span::styled(value, Style::new().fg(theme.text)),
    ])
}

fn paragraph_lines<'a>(theme: &Theme, heading: &'a str, text: &str) -> Vec<Line<'a>> {
    let mut lines = vec![Line::raw(""), Line::styled(heading, Style::new().fg(theme.mauve))];
    lines.extend(
        text.lines()
            .map(|l| Line::styled(l.to_string(), Style::new().fg(theme.text))),
    );
    lines
}

fn history_lines<'a>(theme: &Theme, app: &App, kind: &str, key: &str) -> Vec<Line<'a>> {
    let mut lines = vec![Line::raw(""), Line::styled("History", Style::new().fg(theme.mauve))];
    for r in app.history.iter().filter(|r| r.kind == kind && r.key == key).take(12) {
        lines.push(Line::from(vec![
            Span::styled(format!("{} ", time::stamp(r.at)), Style::new().fg(theme.overlay)),
            Span::styled(format!("{:<12} ", r.actor), Style::new().fg(theme.subtext)),
            Span::styled(r.message.clone(), Style::new().fg(theme.text)),
        ]));
    }
    lines
}

fn detail_lines<'a>(app: &App, theme: &Theme) -> Vec<Line<'a>> {
    let s = &app.snapshot;
    match app.view {
        0 => {
            let Some(r) = app.selected_requirement() else {
                return Vec::new();
            };
            let mut lines = vec![
                Line::from(vec![
                    Span::styled(
                        format!("{} ", r.id),
                        Style::new().fg(theme.mauve).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(r.status.name(), Style::new().fg(status_color(theme, r.status))),
                    Span::styled(if r.said { "  ★ said" } else { "" }, Style::new().fg(theme.peach)),
                ]),
                Line::raw(""),
                Line::styled(
                    r.statement.clone(),
                    Style::new().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
                Line::raw(""),
                label(
                    theme,
                    "area",
                    format!("{} — {}", r.area, s.area(&r.area).map_or("", |a| a.title.as_str())),
                ),
                label(theme, "priority", r.priority.name().into()),
                label(
                    theme,
                    "milestone",
                    if r.milestone.is_empty() {
                        "–".into()
                    } else {
                        format!(
                            "{} — {}",
                            r.milestone,
                            s.milestone(&r.milestone).map_or("", |m| m.title.as_str())
                        )
                    },
                ),
                label(theme, "created", r.created.clone()),
            ];
            if !r.placement.is_empty() {
                lines.push(label(theme, "placed", r.placement.clone()));
            }
            if !r.dropped.is_empty() {
                lines.push(label(theme, "dropped", r.dropped.clone()));
            }
            if !r.detail.is_empty() {
                lines.extend(paragraph_lines(theme, "Detail", &r.detail));
            }
            if !r.words.is_empty() {
                let heading = if r.paraphrased {
                    "In the owner's words (paraphrased)"
                } else {
                    "In the owner's words"
                };
                lines.extend(paragraph_lines(theme, heading, &r.words));
            }
            if !r.why.is_empty() {
                lines.extend(paragraph_lines(theme, "Why", &r.why));
            }
            if !r.note.is_empty() {
                lines.extend(paragraph_lines(theme, "Note", &r.note));
            }
            if !r.reason.is_empty() {
                lines.extend(paragraph_lines(theme, "Dropped because", &r.reason));
            }
            lines.extend(history_lines(theme, app, REQUIREMENT, &r.id));
            lines
        }
        1 => {
            let Some(d) = app.selected_decision() else {
                return Vec::new();
            };
            let mut lines = vec![
                Line::styled(
                    format!("{} — {}", d.id, d.title),
                    Style::new().fg(theme.mauve).add_modifier(Modifier::BOLD),
                ),
                Line::from(vec![
                    Span::styled(d.status.name(), Style::new().fg(decision_color(theme, d.status))),
                    Span::styled(format!(" · {}", d.date), Style::new().fg(theme.subtext)),
                ]),
            ];
            if !d.supersedes.is_empty() {
                lines.push(label(theme, "replaces", d.supersedes.join(", ")));
            }
            if !d.superseded_by.is_empty() {
                lines.push(label(theme, "replaced", d.superseded_by.clone()));
            }
            if !d.answered_by.is_empty() {
                lines.push(label(theme, "answered", d.answered_by.clone()));
            }
            for link in &d.links {
                let kind = LINK_KINDS.iter().find(|k| **k == link.kind).copied().unwrap_or("link");
                lines.push(label(theme, kind, link.to.clone()));
            }
            lines.push(Line::raw(""));
            lines.extend(
                d.body
                    .lines()
                    .map(|l| Line::styled(l.to_string(), Style::new().fg(theme.text))),
            );
            lines.extend(history_lines(theme, app, DECISION, &d.id));
            lines
        }
        2 => {
            let Some(m) = app.selected_milestone() else {
                return Vec::new();
            };
            let mut lines = vec![Line::styled(
                format!("{} — {} ({})", m.id, m.title, m.status.name()),
                Style::new().fg(theme.mauve).add_modifier(Modifier::BOLD),
            )];
            if !m.goal.is_empty() {
                lines.extend(paragraph_lines(theme, "Goal", &m.goal));
            }
            if !m.body.is_empty() {
                lines.push(Line::raw(""));
                lines.extend(
                    m.body
                        .lines()
                        .map(|l| Line::styled(l.to_string(), Style::new().fg(theme.text))),
                );
            }
            lines.push(Line::raw(""));
            lines.push(Line::styled("Requirements", Style::new().fg(theme.mauve)));
            for r in s.requirements.iter().filter(|r| r.milestone == m.id) {
                lines.push(Line::from(vec![
                    Span::styled(format!("{:<10}", r.id), Style::new().fg(theme.text)),
                    Span::styled(
                        format!("{:<9}", r.status.name()),
                        Style::new().fg(status_color(theme, r.status)),
                    ),
                    Span::styled(r.statement.clone(), Style::new().fg(theme.subtext)),
                ]));
            }
            lines
        }
        3 => {
            let Some(d) = app.selected_document() else {
                return Vec::new();
            };
            let mut lines = vec![
                Line::styled(
                    d.title.clone(),
                    Style::new().fg(theme.mauve).add_modifier(Modifier::BOLD),
                ),
                Line::styled(
                    format!(
                        "{}{}",
                        render::path_of(&d.slug),
                        if d.when.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", d.when)
                        }
                    ),
                    Style::new().fg(theme.subtext),
                ),
                Line::raw(""),
            ];
            lines.extend(d.body.lines().map(|l| {
                let style = if l.starts_with('#') {
                    Style::new().fg(theme.mauve)
                } else {
                    Style::new().fg(theme.text)
                };
                Line::styled(l.to_string(), style)
            }));
            if BUILT_IN_DOCUMENTS.contains(&d.slug.as_str()) {
                lines.push(Line::raw(""));
                lines.push(Line::styled(
                    "specpnt adds the rest of this file from the spec's items.",
                    Style::new().fg(theme.overlay),
                ));
            }
            lines
        }
        AREAS_VIEW => {
            let Some(a) = app.selected_area() else {
                return Vec::new();
            };
            let mut lines = vec![
                Line::styled(
                    format!("{} — {}", a.code, a.title),
                    Style::new().fg(theme.mauve).add_modifier(Modifier::BOLD),
                ),
                label(theme, "position", a.position.to_string()),
            ];
            if !a.about.is_empty() {
                lines.extend(paragraph_lines(theme, "About", &a.about));
            }
            lines.push(Line::raw(""));
            lines.push(Line::styled("Requirements", Style::new().fg(theme.mauve)));
            for r in s.requirements.iter().filter(|r| r.area == a.code) {
                lines.push(Line::from(vec![
                    Span::styled(format!("{:<10}", r.id), Style::new().fg(theme.text)),
                    Span::styled(
                        format!("{:<9}", r.status.name()),
                        Style::new().fg(status_color(theme, r.status)),
                    ),
                    Span::styled(r.statement.clone(), Style::new().fg(theme.subtext)),
                ]));
            }
            lines.extend(history_lines(theme, app, AREA, &a.code));
            lines
        }
        _ => {
            let Some(r) = app.selected_revision() else {
                return Vec::new();
            };
            let mut lines = vec![
                Line::styled(
                    r.message.clone(),
                    Style::new().fg(theme.mauve).add_modifier(Modifier::BOLD),
                ),
                label(theme, "revision", r.id.clone()),
                label(theme, "when", time::stamp(r.at)),
                label(theme, "by", r.actor.clone()),
                label(theme, "item", format!("{} {} ({})", r.kind, r.key, r.op)),
                Line::raw(""),
            ];
            let fields = |v: &Value| v.as_object().cloned().unwrap_or_default();
            let (before, after) = (fields(&r.before), fields(&r.after));
            let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                let (old, new) = (before.get(key), after.get(key));
                if old == new {
                    continue;
                }
                let show = |v: Option<&Value>| match v {
                    None | Some(Value::Null) => "–".to_string(),
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                };
                lines.push(Line::styled(key.clone(), Style::new().fg(theme.subtext)));
                if old.is_some() {
                    for l in show(old).lines() {
                        lines.push(Line::styled(format!("  - {l}"), Style::new().fg(theme.red)));
                    }
                }
                if new.is_some() {
                    for l in show(new).lines() {
                        lines.push(Line::styled(format!("  + {l}"), Style::new().fg(theme.green)));
                    }
                }
            }
            lines
        }
    }
}

fn draw_help(frame: &mut Frame, theme: &Theme) {
    let text = "\
gt gT  Ngt   next and previous view; view N (1 requirements … 6 history)
j k  gg G    move; with a count: 5j, 12gg, 3G;  0  the top
Ctrl-d Ctrl-u  half a page;  Tab Shift-Tab  list or detail pane
J K          scroll the detail
/  n N       find in this view, next and previous match; Esc clears
f  [ ]       requirements: by status; one area at a time
a            add, in your editor ($VISUAL or $EDITOR)
e  Enter     edit the selected item in your editor;  E  the project
A            accept the requirement or decision
B            mark the requirement built, saying what proves it
D  P  p      drop it, saying why; back to proposed; next priority
x            remove the document (its history stays)
u            undo: the selected item's last change, or the revision
m            set the message for the next change
c            check the spec
s  S         commit the spec's files now; commit and push
Ctrl-l       redraw and read the spec again
?            these keys;  q  Ctrl-c  quit

Every change is a revision: who made it, and what it was before.";
    let area = frame.area();
    let width = 78.min(area.width.saturating_sub(2));
    let height = 24.min(area.height.saturating_sub(2));
    let rect = centred(area, width, height);
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(text).style(Style::new().fg(theme.text)).block(
            Block::new()
                .borders(Borders::ALL)
                .border_style(Style::new().fg(theme.mauve))
                .title("Keys"),
        ),
        rect,
    );
}

fn centred(area: Rect, width: u16, height: u16) -> Rect {
    Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    }
}

/// A list to read over the views, such as what check found.
fn draw_report(frame: &mut Frame, theme: &Theme, title: &str, lines: &[(String, bool)]) {
    let area = frame.area();
    let width = 100.min(area.width.saturating_sub(2));
    let height = (lines.len() as u16 + 3).min(area.height.saturating_sub(2));
    let rect = centred(area, width, height);
    let text: Vec<Line> = lines
        .iter()
        .map(|(l, error)| Line::styled(l.clone(), Style::new().fg(if *error { theme.red } else { theme.text })))
        .chain([Line::styled("any key closes", Style::new().fg(theme.overlay))])
        .collect();
    frame.render_widget(Clear, rect);
    frame.render_widget(
        Paragraph::new(text).wrap(Wrap { trim: false }).block(
            Block::new()
                .borders(Borders::ALL)
                .border_style(Style::new().fg(theme.mauve))
                .title(title.to_string()),
        ),
        rect,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{NewRequirement, tests::*};
    use ratatui::{Terminal, backend::TestBackend};

    fn screen(terminal: &Terminal<TestBackend>) -> String {
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|c| c.symbol())
            .collect()
    }

    #[test]
    fn the_open_filter_leaves_standing_requirements_out() {
        let project = crate::spec::tests::temp_project();
        let mut spec = crate::spec::tests::new_spec(&project);
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(crate::spec::NewRequirement {
                area: "SAFE".into(),
                statement: "Reads well.".into(),
                placement: "always".into(),
                ..Default::default()
            })?;
            s.set_status("SAFE-001", Status::Accepted, None, None)
        })
        .unwrap();
        let mut app = App::new(&spec).unwrap();
        assert_eq!(STATUS_FILTERS[app.status_filter], "open");
        assert!(app.requirements().is_empty());
        app.status_filter = 0;
        assert_eq!(app.requirements().len(), 1);
        std::fs::remove_dir_all(project).ok();
    }

    #[test]
    fn every_view_draws_and_keys_change_the_spec() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_requirement(NewRequirement {
                area: "SAFE".into(),
                statement: "Nothing is lost.".into(),
                ..Default::default()
            })
        })
        .unwrap();
        spec.actor = "tui".into();
        let theme = Theme::catppuccin_mocha();
        let mut app = App::new(&spec).unwrap();
        for width in [80, 140] {
            let mut terminal = Terminal::new(TestBackend::new(width, 30)).unwrap();
            for (view, title) in VIEWS.iter().enumerate() {
                app.switch(view);
                terminal.draw(|frame| draw(frame, &mut app, &theme)).unwrap();
                let text = screen(&terminal);
                assert!(text.contains("specpnt") && text.contains(title), "{view}");
                if view == 0 {
                    assert!(text.contains("SAFE-001"));
                }
            }
            app.mode = Mode::Help;
            terminal.draw(|frame| draw(frame, &mut app, &theme)).unwrap();
            assert!(screen(&terminal).contains("Keys"));
            app.mode = Mode::Normal;
        }
        app.switch(0);
        let key = |c: char| KeyEvent::from(KeyCode::Char(c));
        handle(&mut app, &mut spec, key('A')).unwrap();
        assert_eq!(spec.requirement("SAFE-001").unwrap().status, Status::Accepted);
        handle(&mut app, &mut spec, key('D')).unwrap();
        for c in "out of scope".chars() {
            handle(&mut app, &mut spec, key(c)).unwrap();
        }
        handle(&mut app, &mut spec, KeyEvent::from(KeyCode::Enter)).unwrap();
        let r = spec.requirement("SAFE-001").unwrap();
        assert_eq!((r.status, r.reason.as_str()), (Status::Dropped, "out of scope"));
        // The open filter hides it now; "all" shows it, and u undoes the drop.
        app.status_filter = 0;
        app.reload(&spec).unwrap();
        handle(&mut app, &mut spec, key('u')).unwrap();
        handle(&mut app, &mut spec, key('y')).unwrap();
        assert_eq!(spec.requirement("SAFE-001").unwrap().status, Status::Accepted);
        assert_eq!(spec.history(None, Some("SAFE-001"), 1).unwrap()[0].actor, "tui");
        assert!(!handle(&mut app, &mut spec, key('q')).unwrap());
        std::fs::remove_dir_all(project).ok();
    }

    /// The family keys (convention 11.3 and 11.4, VIEW-003) and the actions
    /// the viewer lacked (VIEW-004).
    #[test]
    fn family_keys_move_and_the_viewer_runs_every_action() {
        let project = temp_project();
        let mut spec = new_spec(&project);
        spec.change("", |s| {
            s.add_area("SAFE", "safety", "", None)?;
            s.add_area("CORE", "core", "", None)?;
            for statement in ["One.", "Two.", "Three needle.", "Four.", "Five needle."] {
                s.add_requirement(NewRequirement {
                    area: "SAFE".into(),
                    statement: statement.into(),
                    ..Default::default()
                })?;
            }
            Ok(())
        })
        .unwrap();
        spec.actor = "tui".into();
        let mut app = App::new(&spec).unwrap();
        fn press(app: &mut App, spec: &mut Spec, keys: &str) {
            for c in keys.chars() {
                handle(app, spec, KeyEvent::from(KeyCode::Char(c))).unwrap();
            }
        }
        // Digits are counts; gg and G take them; 0 alone goes to the top.
        press(&mut app, &mut spec, "3j");
        assert_eq!(app.selected(), Some(3));
        press(&mut app, &mut spec, "2gg");
        assert_eq!(app.selected(), Some(1));
        press(&mut app, &mut spec, "G");
        assert_eq!(app.selected(), Some(4));
        press(&mut app, &mut spec, "0");
        assert_eq!(app.selected(), Some(0));
        // gt, gT and Ngt change views; digits alone do not.
        press(&mut app, &mut spec, "gt");
        assert_eq!(app.view, 1);
        press(&mut app, &mut spec, "gT");
        assert_eq!(app.view, 0);
        press(&mut app, &mut spec, "5gt");
        assert_eq!(app.view, AREAS_VIEW);
        press(&mut app, &mut spec, "1gt");
        assert_eq!(app.view, 0);
        // Find moves to a match without hiding the rest; n and N go on.
        press(&mut app, &mut spec, "/needle");
        handle(&mut app, &mut spec, KeyEvent::from(KeyCode::Enter)).unwrap();
        assert_eq!((app.selected(), app.len(0)), (Some(2), 5));
        press(&mut app, &mut spec, "n");
        assert_eq!(app.selected(), Some(4));
        press(&mut app, &mut spec, "n");
        assert_eq!(app.selected(), Some(2));
        press(&mut app, &mut spec, "N");
        assert_eq!(app.selected(), Some(4));
        // Tab moves focus to the detail, where j scrolls instead of moving.
        handle(&mut app, &mut spec, KeyEvent::from(KeyCode::Tab)).unwrap();
        press(&mut app, &mut spec, "j");
        assert_eq!((app.selected(), app.scroll), (Some(4), 1));
        handle(&mut app, &mut spec, KeyEvent::from(KeyCode::BackTab)).unwrap();
        // Ctrl-l reads the spec again and asks for a fresh screen.
        handle(
            &mut app,
            &mut spec,
            KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL),
        )
        .unwrap();
        assert!(app.redraw);
        // m sets the next change's message, which the change then carries.
        press(&mut app, &mut spec, "m");
        press(&mut app, &mut spec, "Settled in review");
        handle(&mut app, &mut spec, KeyEvent::from(KeyCode::Enter)).unwrap();
        press(&mut app, &mut spec, "A");
        let last = &spec.history(None, None, 1).unwrap()[0];
        assert_eq!(
            (last.key.as_str(), last.message.as_str()),
            ("SAFE-005", "accept SAFE-005 — Settled in review")
        );
        assert!(app.message.is_empty());
        // c runs check; an area without requirements is reported.
        press(&mut app, &mut spec, "c");
        assert!(matches!(&app.mode, Mode::Report { lines, .. } if lines.iter().any(|(l, _)| l.contains("CORE"))));
        press(&mut app, &mut spec, "x");
        assert_eq!(app.mode, Mode::Normal);
        // Areas have a view and are added and edited there; E edits the project.
        press(&mut app, &mut spec, "5gt");
        press(&mut app, &mut spec, "a");
        assert_eq!(app.pending.take(), Some(Edit::AddArea));
        press(&mut app, &mut spec, "e");
        assert!(matches!(app.pending.take(), Some(Edit::Area(_))));
        press(&mut app, &mut spec, "E");
        assert_eq!(app.pending.take(), Some(Edit::Project));
        // S asks before it pushes; s commits, here with nothing to commit.
        press(&mut app, &mut spec, "S");
        assert!(matches!(
            app.mode,
            Mode::Confirm {
                purpose: Purpose::Push,
                ..
            }
        ));
        press(&mut app, &mut spec, "n");
        assert_eq!(app.mode, Mode::Normal);
        std::fs::remove_dir_all(project).ok();
    }
}
