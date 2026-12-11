//! Which specs let an agent's granted powers take effect: the per-user half
//! of a grant (convention 8.3). `specpnt mcp --allow-content` is honoured
//! only when this file, outside any project, also allows `content` for that
//! spec; otherwise the server refuses to start and names both halves.
//!
//! The file is `allow.ini` in the OS's per-user config folder. It is never
//! read from `SPECPNT_HOME`: trust is not taken from an environment
//! variable a project could set (convention 8.9).
//!
//! ```ini
//! [C:/Users/me/Projects/thing/spec]
//! allow = content write
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};

/// Powers that need the per-user half. `push` is an outward action granted
/// at launch alone.
pub const POWERS: &[&str] = &["content", "write", "accept"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// The spec folder, with forward slashes.
    pub spec: String,
    pub allow: Vec<String>,
}

/// The OS's per-user config folder for specpnt, ignoring `SPECPNT_HOME`.
pub fn dir() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.map(|b| b.join("specpnt"))
}

pub fn path() -> Result<PathBuf> {
    dir()
        .map(|d| d.join("allow.ini"))
        .context("cannot find the per-user config folder")
}

/// A spec folder as the file names it: absolute, forward slashes, no
/// Windows `\\?\` prefix.
pub fn key(spec: &Path) -> String {
    let full = fs::canonicalize(spec).unwrap_or_else(|_| spec.to_path_buf());
    let text = full.to_string_lossy().replace('\\', "/");
    text.strip_prefix("//?/").unwrap_or(&text).to_string()
}

fn same(a: &str, b: &str) -> bool {
    if cfg!(windows) || cfg!(target_os = "macos") {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

pub fn load() -> Result<Vec<Entry>> {
    let path = path()?;
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    parse(&text).with_context(|| format!("in {}", path.display()))
}

pub fn parse(text: &str) -> Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(spec) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            entries.push(Entry {
                spec: spec.trim().to_string(),
                allow: Vec::new(),
            });
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            bail!("line {}: expected `allow = ...` or `[spec folder]`", n + 1);
        };
        let Some(entry) = entries.last_mut() else {
            bail!("line {}: `{}` comes before any `[spec folder]`", n + 1, name.trim());
        };
        if name.trim() != "allow" {
            bail!("line {}: the only setting is `allow`", n + 1);
        }
        for power in value.split([' ', ',']).filter(|p| !p.is_empty()) {
            if !POWERS.contains(&power) {
                bail!("line {}: `{power}` is not a power: {}", n + 1, POWERS.join(", "));
            }
            entry.allow.push(power.to_string());
        }
    }
    Ok(entries)
}

pub fn write(entries: &[Entry]) -> Result<()> {
    let path = path()?;
    fs::create_dir_all(path.parent().context("no folder")?)?;
    let mut text = String::from(
        "# Specs on which an agent's granted powers take effect. Changed with\n\
         # `specpnt config set` and `specpnt config remove`.\n",
    );
    for e in entries {
        text.push_str(&format!("\n[{}]\nallow = {}\n", e.spec, e.allow.join(" ")));
    }
    fs::write(&path, text).with_context(|| format!("cannot write {}", path.display()))
}

pub fn find<'a>(entries: &'a [Entry], spec: &Path) -> Option<&'a Entry> {
    let key = key(spec);
    entries.iter().find(|e| same(&e.spec, &key))
}

/// Powers granted at launch that this spec does not allow.
pub fn missing(spec: &Path, granted: &[&str]) -> Result<Vec<String>> {
    let entries = load()?;
    let allowed = find(&entries, spec).map(|e| e.allow.clone()).unwrap_or_default();
    Ok(granted
        .iter()
        .filter(|p| POWERS.contains(p) && !allowed.iter().any(|a| a == *p))
        .map(|p| p.to_string())
        .collect())
}

/// Set (merge) or replace the powers allowed for a spec.
pub fn set(spec: &Path, allow: &[String]) -> Result<Entry> {
    for power in allow {
        if !POWERS.contains(&power.as_str()) {
            bail!("`{power}` is not a power: {}", POWERS.join(", "));
        }
    }
    let mut entries = load()?;
    let key = key(spec);
    let entry = match entries.iter_mut().find(|e| same(&e.spec, &key)) {
        Some(entry) => entry,
        None => {
            entries.push(Entry {
                spec: key,
                allow: Vec::new(),
            });
            entries.last_mut().expect("just pushed")
        }
    };
    for power in allow {
        if !entry.allow.contains(power) {
            entry.allow.push(power.clone());
        }
    }
    let entry = entry.clone();
    write(&entries)?;
    Ok(entry)
}

pub fn remove(spec: &Path) -> Result<bool> {
    let mut entries = load()?;
    let key = key(spec);
    let before = entries.len();
    entries.retain(|e| !same(&e.spec, &key));
    write(&entries)?;
    Ok(entries.len() != before)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_names_specs_and_their_powers_and_nothing_else() {
        let entries = parse("# hi\n[C:/p/spec]\nallow = content, write\n\n[/q/spec]\nallow = accept\n").unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].allow, vec!["content", "write"]);
        assert!(parse("[x]\nallow = everything\n").is_err());
        assert!(parse("allow = content\n").is_err());
        assert!(parse("[x]\ncolour = red\n").is_err());
    }
}
