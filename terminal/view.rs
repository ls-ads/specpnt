use super::*;
pub(super) mod editor {
    pub enum Outcome {
        Saved(String),
        Failed(String),
        SavedThenFailed { text: String, error: String },
    }
}
pub(super) fn inspection(app: &mut App, _: &Spec) {
    app.tell("Local snapshot · no Git, agent or network access")
}
pub(super) fn check(app: &mut App, spec: &mut Spec) {
    let bad = spec
        .data
        .requirements
        .iter()
        .filter(|r| split_requirement_id(&r.id).is_err() || spec.data.area(&r.area).is_none())
        .count();
    app.tell(format!(
        "{bad} invalid requirement IDs or missing areas · full check in desktop"
    ))
}
pub(super) fn sync(app: &mut App, _: &mut Spec, _: bool) {
    app.tell("Use Export for a browser copy. Git sync requires the desktop.")
}
pub(crate) struct Browser {
    app: App,
    spec: Spec,
    effect: Value,
    editing: Option<Edit>,
}
impl Browser {
    pub(crate) fn new(data: Value) -> Self {
        let mut spec = Spec::default();
        spec.now = data["now"].as_i64().unwrap_or_default();
        let decoded = serde_json::from_value(data["snapshot"].clone());
        let error = decoded.as_ref().err().map(ToString::to_string);
        spec.data = decoded.unwrap_or_default();
        spec.store.0 = serde_json::from_value(data["history"].clone()).unwrap_or_default();
        let mut app = App::new(&spec).unwrap();
        if let Some(e) = error {
            app.warn(e)
        }
        Self {
            spec,
            app,
            effect: Value::Null,
            editing: None,
        }
    }
    pub(crate) fn draw(&mut self, f: &mut Frame) {
        draw(f, &mut self.app, &Theme::catppuccin_mocha())
    }
    pub(crate) fn key(&mut self, k: KeyEvent, _: u16) -> bool {
        match handle(&mut self.app, &mut self.spec, k) {
            Ok(false) => return true,
            Err(e) => self.app.warn(e.to_string()),
            _ => {}
        }
        if let Some(edit) = self.app.pending.take() {
            let mut form = None;
            let result = run_edit(&mut self.spec, &edit, "", &mut |t| {
                form = Some(t.to_owned());
                editor::Outcome::Saved(t.to_owned())
            });
            if let Some(text) = form {
                self.editing = Some(edit);
                self.effect = json!({"type":"edit","title":"Specpnt · edit form","text":text});
            } else if let Err(e) = result {
                self.app.warn(e.to_string())
            }
        }
        false
    }
    pub(crate) fn update(&mut self, data: Value) {
        self.spec.now = data["now"].as_i64().unwrap_or(self.spec.now);
        if let Some(edit) = self.editing.take() {
            if let Some(text) = data["text"].as_str() {
                let msg = std::mem::take(&mut self.app.message);
                match run_edit(&mut self.spec, &edit, &msg, &mut |_| {
                    editor::Outcome::Saved(text.into())
                }) {
                    Ok(Some(note)) => self.app.tell(note),
                    Ok(None) => {}
                    Err(e) => {
                        self.app.warn(e.to_string());
                        self.editing = Some(edit);
                        self.effect = json!({"type":"edit","title":e.to_string(),"text":text});
                    }
                }
            }
        }
    }
    pub(crate) fn effect(&mut self) -> Value {
        if std::mem::take(&mut self.spec.changed) {
            let _ = self.app.reload(&self.spec);
            return json!({"type":"save","snapshot":self.spec.data,"history":self.spec.store.0});
        }
        self.effect.take()
    }
}
