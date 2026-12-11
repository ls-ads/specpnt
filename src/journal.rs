//! The journal: every revision as one JSON line, in `.specpnt/journal.jsonl`.
//! (VER-002)
//!
//! It is the form of the spec git keeps. Lines are only ever appended, and
//! the spec's `.gitattributes` merges the file with git's `union` driver,
//! so two machines that both changed the spec merge without a conflict.
//! Whatever order the lines end up in, each revision's ID says when it was
//! made, and the database is rebuilt in that order.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::Path,
};

use anyhow::{Context, Result, bail};

use crate::store::Revision;

pub fn read(path: &Path) -> Result<Vec<Revision>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("cannot read {}", path.display())),
    };
    let mut revisions = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("<<<<<<<") || line.starts_with("=======") || line.starts_with(">>>>>>>") {
            bail!(
                "{} has git conflict markers (line {}): delete the marker lines and keep every revision line, \
                 then run specpnt again. Add `.specpnt/journal.jsonl merge=union` to the spec's .gitattributes \
                 so this does not happen again.",
                path.display(),
                number + 1
            );
        }
        let revision: Revision = serde_json::from_str(line)
            .with_context(|| format!("{} line {} is not a revision", path.display(), number + 1))?;
        revisions.push(revision);
    }
    Ok(revisions)
}

pub fn append(path: &Path, revisions: &[Revision]) -> Result<()> {
    if revisions.is_empty() {
        return Ok(());
    }
    let mut text = String::new();
    for revision in revisions {
        text.push_str(&serde_json::to_string(revision)?);
        text.push('\n');
    }
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    file.write_all(text.as_bytes())?;
    file.sync_data()?;
    Ok(())
}

/// The file's size and modification time: when they have not moved since
/// the last look, nothing outside specpnt changed the journal.
pub fn signature(path: &Path) -> String {
    match fs::metadata(path) {
        Ok(meta) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{}:{modified}", meta.len())
        }
        Err(_) => "absent".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn revisions_round_trip_and_conflict_markers_are_explained() {
        let path = std::env::temp_dir().join(format!("specpnt-journal-{}.jsonl", crate::store::random_tag()));
        let revision = Revision {
            id: "0000000000001-aa".into(),
            at: 1,
            actor: "cli".into(),
            kind: "area".into(),
            key: "SAFE".into(),
            op: "create".into(),
            before: serde_json::Value::Null,
            after: json!({"code": "SAFE"}),
            message: "add".into(),
            batch: String::new(),
        };
        append(&path, std::slice::from_ref(&revision)).unwrap();
        append(&path, std::slice::from_ref(&revision)).unwrap();
        assert_eq!(read(&path).unwrap(), vec![revision.clone(), revision]);
        fs::write(&path, "<<<<<<< HEAD\n").unwrap();
        assert!(format!("{:#}", read(&path).unwrap_err()).contains("merge=union"));
        fs::remove_file(path).ok();
    }
}
