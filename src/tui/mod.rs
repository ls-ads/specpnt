//! The viewer: the spec for a person to read and, when needed, change by
//! hand. (VIEW-001)
//!
//! It follows the database live: a change an agent makes over MCP, or a
//! `git pull` that brings in revisions, shows within a couple of seconds.
//! Every change made here goes through `spec` with actor `tui`, exactly as
//! the CLI's do, so it is validated, versioned, written out and committed
//! the same way. Long text is edited in the person's own editor. (VIEW-002)

pub mod editor;
pub mod form;
pub mod theme;

use std::time::{Duration, Instant};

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

const VIEWS: [&str; 5] = ["Requirements", "Decisions", "Roadmap", "Documents", "History"];
const STATUS_FILTERS: [&str; 6] = ["all", "open", "proposed", "accepted", "built", "dropped"];
const DECISION_FILTERS: [&str; 5] = ["all", "open", "proposed", "accepted", "superseded"];

#[derive(Clone, Debug, PartialEq)]
enum Purpose {
    Built(String),
    Drop(String),
    Revert(String),
    DeleteDocument(String),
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
}

struct App {
    view: usize,
    tables: [TableState; 5],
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
                "open" => matches!(r.status, Status::Proposed | Status::Accepted),
                name => r.status.name() == name,
            })
            .filter(|r| area.is_none_or(|a| a == r.area))
            .filter(|r| self.matches_query(&[&r.id, &r.statement, &r.why, &r.note]))
            .collect()
    }

    fn decisions(&self) -> Vec<&Decision> {
        self.snapshot
            .decisions
            .iter()
            .filter(|d| self.decision_filter == 0 || d.status.name() == DECISION_FILTERS[self.decision_filter])
            .filter(|d| self.matches_query(&[&d.id, &d.title, &d.body]))
            .collect()
    }

    fn documents(&self) -> Vec<&Document> {
        self.snapshot
            .documents
            .iter()
            .filter(|d| self.matches_query(&[&d.slug, &d.title, &d.body]))
            .collect()
    }

    fn revisions(&self) -> Vec<&Revision> {
        self.history
            .iter()
            .filter(|r| self.matches_query(&[&r.key, &r.message, &r.actor, &r.kind]))
            .collect()
    }

    fn len(&self, view: usize) -> usize {
        match view {
            0 => self.requirements().len(),
            1 => self.decisions().len(),
            2 => self.snapshot.milestones.len(),
            3 => self.documents().len(),
            _ => self.revisions().len(),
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
            _ => None,
        }
    }

    fn switch(&mut self, view: usize) {
        self.view = view;
        self.scroll = 0;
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
    let mut refreshed = Instant::now();
    let result = (|| -> Result<()> {
        loop {
            if refreshed.elapsed() > Duration::from_secs(2) {
                refreshed = Instant::now();
                match spec.refresh() {
                    Ok(0) => {}
                    Ok(n) => app.tell(format!("took in {n} revisions from the journal")),
                    Err(error) => app.warn(format!("{error:#}")),
                }
            }
            if spec.store.last_seq()? != app.seq {
                app.reload(spec)?;
            }
            terminal.draw(|frame| draw(frame, &mut app, &theme))?;
            if let Some(edit) = app.pending.take() {
                ratatui::restore();
                let result = run_edit(spec, &edit);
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
    match spec.change("", |spec| tools::call(spec, name, &args)) {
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
        Mode::Help => app.mode = Mode::Normal,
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
                app.tables[app.view].select(Some(0));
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
                    Purpose::Built(id) => act(
                        app,
                        spec,
                        "set_status",
                        json!({"ids": [id], "status": "built", "note": text}),
                    ),
                    Purpose::Drop(id) => act(
                        app,
                        spec,
                        "set_status",
                        json!({"ids": [id], "status": "dropped", "reason": text}),
                    ),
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
                    Purpose::DeleteDocument(slug) => act(app, spec, "delete_document", json!({"slug": slug})),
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

fn normal_key(app: &mut App, spec: &mut Spec, key: KeyEvent) -> Result<bool> {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    app.note = None;
    let table = &mut app.tables[app.view];
    match key.code {
        KeyCode::Char('q') => return Ok(false),
        KeyCode::Esc if !app.query.is_empty() => app.query.clear(),
        KeyCode::Esc => return Ok(false),
        KeyCode::Char('?') => app.mode = Mode::Help,
        KeyCode::Char(c @ '1'..='5') => app.switch(usize::from(c as u8 - b'1')),
        KeyCode::Tab => app.switch((app.view + 1) % VIEWS.len()),
        KeyCode::BackTab => app.switch((app.view + VIEWS.len() - 1) % VIEWS.len()),
        KeyCode::Char('d') if control => app.scroll = app.scroll.saturating_add(10),
        KeyCode::Char('u') if control => app.scroll = app.scroll.saturating_sub(10),
        KeyCode::Char('J') | KeyCode::PageDown => app.scroll = app.scroll.saturating_add(3),
        KeyCode::Char('K') | KeyCode::PageUp => app.scroll = app.scroll.saturating_sub(3),
        KeyCode::Down | KeyCode::Char('j') => {
            table.select_next();
            app.scroll = 0;
        }
        KeyCode::Up | KeyCode::Char('k') => {
            table.select_previous();
            app.scroll = 0;
        }
        KeyCode::Char('g') | KeyCode::Home => {
            table.select_first();
            app.scroll = 0;
        }
        KeyCode::Char('G') | KeyCode::End => {
            table.select_last();
            app.scroll = 0;
        }
        KeyCode::Char('/') => app.mode = Mode::Search(app.query.clone()),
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
        KeyCode::Char('r') => match spec.refresh() {
            Ok(n) => app.tell(format!("refreshed; {n} revisions came in from the journal")),
            Err(error) => app.warn(format!("{error:#}")),
        },
        KeyCode::Char('s') => match spec
            .render(false, false)
            .and_then(|_| spec.commit_owned("Update the spec"))
        {
            Ok(Some(commit)) => app.tell(format!("committed {commit}")),
            Ok(None) => app.tell("nothing to commit"),
            Err(error) => app.warn(format!("{error:#}")),
        },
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
                _ => return Ok(true),
            })
        }
        KeyCode::Char('e') | KeyCode::Enter if app.view < 4 => {
            app.pending = match app.view {
                0 => app.selected_requirement().map(|r| Edit::Requirement(r.id.clone())),
                1 => app.selected_decision().map(|d| Edit::Decision(d.id.clone())),
                2 => app.selected_milestone().map(|m| Edit::Milestone(m.id.clone())),
                _ => app.selected_document().map(|d| Edit::Document(d.slug.clone())),
            }
        }
        KeyCode::Char('A') => match app.view {
            0 => {
                if let Some(id) = app.selected_requirement().map(|r| r.id.clone()) {
                    act(app, spec, "set_status", json!({"ids": [id], "status": "accepted"}));
                }
            }
            1 => {
                if let Some(id) = app.selected_decision().map(|d| d.id.clone()) {
                    act(
                        app,
                        spec,
                        "set_decision_status",
                        json!({"id": id, "status": "accepted"}),
                    );
                }
            }
            _ => {}
        },
        KeyCode::Char('P') if app.view == 0 => {
            if let Some(id) = app.selected_requirement().map(|r| r.id.clone()) {
                act(app, spec, "set_status", json!({"ids": [id], "status": "proposed"}));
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
                act(app, spec, "update_requirement", args);
            }
        }
        KeyCode::Char('x') if app.view == 3 => {
            if let Some(d) = app.selected_document() {
                app.mode = Mode::Confirm {
                    prompt: format!("delete {}? (its history stays) y/n", render::path_of(&d.slug)),
                    purpose: Purpose::DeleteDocument(d.slug.clone()),
                };
            }
        }
        KeyCode::Char('u') => {
            let target = if app.view == 4 {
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
fn run_edit(spec: &mut Spec, edit: &Edit) -> Result<Option<String>> {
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
                ("said", "no".into()),
            ],
            vec![("why", String::new()), ("note", String::new())],
        ),
        Edit::Requirement(id) => {
            let r = snapshot.requirement(id).ok_or_else(|| anyhow!("{id} is gone"))?;
            (
                format!("{} ({})", r.id, r.status.name()),
                vec![
                    ("statement", r.statement.clone()),
                    ("priority", r.priority.name().into()),
                    ("milestone", r.milestone.clone()),
                    ("said", yes_no(r.said)),
                ],
                vec![("why", r.why.clone()), ("note", r.note.clone())],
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
                ("order", String::new()),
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
                    ("order", d.position.map(|p| p.to_string()).unwrap_or_default()),
                    ("when", d.when.clone()),
                ],
                vec![("body", d.body.clone())],
            )
        }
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
            for key in ["area", "statement", "priority", "milestone"] {
                if let Some(v) = field(&f, key).filter(|v| !v.is_empty()) {
                    args.insert(key.into(), json!(v));
                }
            }
            for key in ["why", "note"] {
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
            if let Some(said) = flag("said")
                && said != r.said
            {
                args.insert("said".into(), json!(said));
            }
            ("update_requirement", args)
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
            ("update_decision", args)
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
            let order = field(&f, "order").unwrap_or_default();
            let position = order.trim().parse::<i64>().ok();
            if position != existing.position && (position.is_some() || order.trim().is_empty()) {
                args.insert("position".into(), json!(position));
            }
            if matches!(edit, Edit::Document(_)) {
                args.insert("expect_version".into(), json!(spec.version(DOCUMENT, &slug)?));
            }
            ("write_document", args)
        }
    };
    let (_, outcome) = spec.change("", |spec| tools::call(spec, name, &Value::Object(args)))?;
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
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .scroll((app.scroll, 0))
            .block(
                Block::new()
                    .borders(Borders::ALL)
                    .border_style(Style::new().fg(theme.surface2))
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
            None => Line::styled(keys_hint(app.view), Style::new().fg(theme.overlay)),
        },
    };
    frame.render_widget(Paragraph::new(footer), foot);

    if app.mode == Mode::Help {
        draw_help(frame, theme);
    }
}

fn keys_hint(view: usize) -> &'static str {
    match view {
        0 => {
            "jk move  / find  f status  [] area  a add  e edit  A accept  B built  D drop  p priority  u undo  ? keys  q quit"
        }
        1 => "jk move  / find  f status  a add  e edit  A accept  u undo  ? keys  q quit",
        2 => "jk move  a add  e edit  u undo  ? keys  q quit",
        3 => "jk move  / find  a add  e edit  x delete  u undo  J/K scroll  ? keys  q quit",
        _ => "jk move  / find  u undo the selected revision  ? keys  q quit",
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
        _ => (
            vec!["Time", "By", "Change"],
            vec![Constraint::Length(16), Constraint::Length(4), Constraint::Min(10)],
            app.revisions()
                .iter()
                .map(|r| {
                    let color = match r.actor.as_str() {
                        "mcp" => theme.mauve,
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
    let table = Table::new(rows, widths)
        .header(Row::new(header).style(header_style))
        .row_highlight_style(theme.cursor_style(true))
        .block(
            Block::new()
                .borders(Borders::ALL)
                .border_style(Style::new().fg(theme.mauve))
                .title(title),
        );
    frame.render_stateful_widget(table, area, &mut app.tables[app.view]);
    if empty {
        let hint = match app.view {
            0 if app.snapshot.areas.is_empty() => "No areas yet: `specpnt area add CODE --title ...`",
            0 => "No requirements here: `a` adds one, `f` changes the filter.",
            1 => "No decisions here: `a` records one.",
            2 => "No milestones yet: `a` adds one.",
            3 => "Nothing matches.",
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
            Span::styled(format!("{:<4}", r.actor), Style::new().fg(theme.subtext)),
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
1-5 Tab      views: requirements, decisions, roadmap, documents, history
j k g G      move;  J K  Ctrl-d Ctrl-u  scroll the detail
/            find in this view (Enter keeps it, Esc clears it)
f            requirements: all, open, proposed, accepted, built, dropped
[ ]          requirements: one area at a time
a            add, in your editor ($VISUAL or $EDITOR)
e  Enter     edit the selected item in your editor
A            accept the requirement or decision
B            mark the requirement built, saying what proves it
D            drop the requirement, saying why
P  p         put back to proposed; next priority
x            delete the document (its history stays)
u            undo: the selected item's last change, or the selected revision
s            commit the spec's files now
r            read the journal again (after a git pull)
q  Esc       quit

Every change is a revision: who made it, and what it was before.";
    let area = frame.area();
    let width = 78.min(area.width.saturating_sub(2));
    let height = 22.min(area.height.saturating_sub(2));
    let rect = Rect {
        x: area.x + (area.width.saturating_sub(width)) / 2,
        y: area.y + (area.height.saturating_sub(height)) / 2,
        width,
        height,
    };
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
}
