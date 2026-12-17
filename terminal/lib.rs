#![cfg(target_family = "wasm")]
#![allow(dead_code, unused_imports)]
include!("runtime.rs");
#[path = "../src/tui/mod.rs"]
mod tui;
use tui::browser::Browser;
#[path = "../src/model.rs"]
mod model;
#[path = "../src/time.rs"]
mod time;
mod folders {
    pub fn config_dir() -> Option<std::path::PathBuf> {
        None
    }
}
mod render {
    pub fn path_of(slug: &str) -> String {
        format!("{slug}.md")
    }
}
mod store {
    use serde::{Deserialize, Serialize};
    use serde_json::Value;
    include!("../src/revision.rs");
}
mod spec {
    use crate::{model::*, store::Revision};
    use anyhow::{Result, ensure};
    use serde::Serialize;
    use serde_json::Value;
    use std::collections::BTreeMap;
    include!("../src/snapshot.rs");
    pub fn short(id: &str) -> &str {
        id.get(..18).unwrap_or(id)
    }
    #[derive(Default)]
    pub struct LocalHistory(pub Vec<Revision>);
    impl LocalHistory {
        pub fn last_seq(&self) -> Result<i64> {
            Ok(self.0.len() as i64)
        }
    }
    #[derive(Default)]
    pub struct Spec {
        pub data: Snapshot,
        pub store: LocalHistory,
        pub changed: bool,
        pub now: i64,
    }
    pub struct Outcome {
        pub changes: Vec<String>,
        pub notes: Vec<String>,
        pub commit: Option<String>,
    }
    impl Spec {
        pub fn snapshot(&self) -> Result<Snapshot> {
            Ok(self.data.clone())
        }
        pub fn history(&self, _: Option<&str>, _: Option<&str>, limit: usize) -> Result<Vec<Revision>> {
            Ok(self.store.0.iter().take(limit).cloned().collect())
        }
        pub fn version(&self, _: &str, _: &str) -> Result<i64> {
            self.store.last_seq()
        }
        pub fn refresh(&mut self) -> Result<usize> {
            Ok(0)
        }
        pub fn change<F: FnOnce(&mut Self) -> Result<String>>(
            &mut self,
            message: &str,
            call: F,
        ) -> Result<((), Outcome)> {
            let change = call(self)?;
            if let Some(r) = self.store.0.first_mut() {
                r.message = message.into()
            }
            self.changed = true;
            Ok((
                (),
                Outcome {
                    changes: vec![change],
                    notes: vec![],
                    commit: None,
                },
            ))
        }
    }
}
mod tools {
    use super::{model::*, spec::Spec, store::Revision};
    use anyhow::{Result, bail, ensure};
    use serde_json::{Value, json};
    pub fn call(spec: &mut Spec, name: &str, args: &Value) -> Result<String> {
        let mut data = serde_json::to_value(&spec.data)?;
        let id = args["id"].as_str().or(args["ids"][0].as_str()).unwrap_or("");
        let (collection, kind, field) = match name {
            "add_requirement" | "edit_requirement" | "build" | "drop" | "propose" => {
                ("requirements", REQUIREMENT, "id")
            }
            "accept" if spec.data.requirement(id).is_some() => ("requirements", REQUIREMENT, "id"),
            "accept" | "add_decision" | "edit_decision" => ("decisions", DECISION, "id"),
            "set_document" | "remove_document" => ("documents", DOCUMENT, "slug"),
            "set_milestone" => ("milestones", MILESTONE, "id"),
            "add_area" | "edit_area" => ("areas", AREA, "code"),
            _ => bail!("This action requires a native spec and journal"),
        };
        let items = data[collection].as_array_mut().unwrap();
        let mut key = args[field].as_str().unwrap_or(id).to_owned();
        let mut entry = json!({});
        if name == "add_requirement" {
            let area = args["area"].as_str().unwrap_or("");
            ensure!(spec.data.area(area).is_some(), "Choose an existing area");
            let n = spec
                .data
                .requirements
                .iter()
                .filter_map(|r| split_requirement_id(&r.id).ok())
                .filter(|(a, _)| a == area)
                .map(|(_, n)| n)
                .max()
                .unwrap_or(0);
            key = requirement_id(area, n.checked_add(1).ok_or_else(|| anyhow::anyhow!("No IDs left"))?);
            entry = json!({"id":key,"status":"proposed","priority":"unstated"});
        }
        ensure!(!key.is_empty(), "Enter an ID or use the desktop app to allocate one");
        let at = items.iter().position(|i| i[field] == key);
        let before = at.map(|i| items[i].clone()).unwrap_or(Value::Null);
        if let Some(i) = at {
            entry = items.remove(i)
        }
        for (k, v) in args.as_object().unwrap() {
            if !matches!(k.as_str(), "expect_version" | "ids") {
                entry[k] = v.clone()
            }
        }
        match name {
            "build" => entry["status"] = json!("built"),
            "accept" => entry["status"] = json!("accepted"),
            "drop" => entry["status"] = json!("dropped"),
            "propose" => entry["status"] = json!("proposed"),
            "remove_document" => entry = Value::Null,
            _ => {}
        }
        if !entry.is_null() {
            items.insert(at.unwrap_or(items.len()), entry.clone())
        }
        spec.data = serde_json::from_value(data)?;
        spec.store.0.insert(
            0,
            Revision {
                id: format!("browser-{}", spec.store.0.len() + 1),
                at: spec.now,
                actor: "browser".into(),
                kind: kind.into(),
                key: key.clone(),
                op: name.into(),
                before,
                after: entry,
                message: String::new(),
                batch: String::new(),
            },
        );
        Ok(format!("{key} · browser copy changed"))
    }
}
