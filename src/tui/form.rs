//! The small text form the viewer hands to the person's editor: `key: value`
//! lines for the short fields, then `--- name ---` sections for the long,
//! Markdown ones.
//!
//! ```text
//! # specpnt: SAFE-003. Lines starting with # above the first section are comments.
//! statement: Nothing is lost.
//! priority: must
//! --- why ---
//! Because.
//! ```

use std::collections::BTreeMap;

use anyhow::{Result, bail};

pub struct Form {
    pub fields: BTreeMap<String, String>,
    pub sections: BTreeMap<String, String>,
}

pub fn write(heading: &str, fields: &[(&str, String)], sections: &[(&str, String)]) -> String {
    let mut text = format!(
        "# specpnt: {heading}\n# Save and close to apply; close without saving to change nothing.\n# Lines starting \
         with # above the first --- section are comments.\n"
    );
    for (key, value) in fields {
        text.push_str(&format!("{key}: {value}\n"));
    }
    for (name, body) in sections {
        text.push_str(&format!("--- {name} ---\n"));
        if !body.is_empty() {
            text.push_str(body.trim_end());
            text.push('\n');
        }
    }
    text
}

fn section_name(line: &str) -> Option<String> {
    let inner = line.trim().strip_prefix("---")?.strip_suffix("---")?.trim();
    (!inner.is_empty() && !inner.contains("---")).then(|| inner.to_ascii_lowercase())
}

pub fn parse(text: &str) -> Result<Form> {
    let mut fields = BTreeMap::new();
    let mut sections: BTreeMap<String, String> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if let Some(name) = section_name(line) {
            sections.entry(name.clone()).or_default();
            current = Some(name);
            continue;
        }
        match &current {
            Some(name) => {
                let body = sections.entry(name.clone()).or_default();
                body.push_str(line);
                body.push('\n');
            }
            None => {
                let trimmed = line.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let Some((key, value)) = trimmed.split_once(':') else {
                    bail!("`{trimmed}` is not a `key: value` line");
                };
                fields.insert(key.trim().to_ascii_lowercase(), value.trim().to_string());
            }
        }
    }
    for body in sections.values_mut() {
        *body = body.trim().to_string();
    }
    Ok(Form { fields, sections })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_form_round_trips_with_markdown_headings_in_sections() {
        let text = write(
            "SAFE-001",
            &[("statement", "Keep: it.".into()), ("priority", "must".into())],
            &[("why", "# Not a comment\n\nTwo.".into()), ("note", String::new())],
        );
        let form = parse(&text).unwrap();
        assert_eq!(form.fields["statement"], "Keep: it.");
        assert_eq!(form.sections["why"], "# Not a comment\n\nTwo.");
        assert_eq!(form.sections["note"], "");
        assert!(parse("no colon here\n").is_err());
    }
}
