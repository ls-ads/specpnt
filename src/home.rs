//! Where a spec lives.
//!
//! A spec is a folder, normally `spec/` inside a project, holding a
//! `.specpnt/` folder:
//!
//! - `specpnt.sqlite3` — the database, the driver. Never committed.
//! - `journal.jsonl` — every revision as a JSON line. Committed; a fresh
//!   clone rebuilds the database from it.
//! - `manifest.json` — the files specpnt wrote and what it wrote in them, so
//!   it never overwrites a file it did not write or that was edited by hand.
//! - `settings.json` — whether each change is committed as it is made.
//!
//! Everything else in the folder is either a Markdown file specpnt writes
//! from the database, or the person's own (evidence, research), which
//! specpnt leaves alone.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

pub const META_DIR: &str = ".specpnt";

#[derive(Clone, Debug)]
pub struct Home {
    /// The spec folder.
    pub dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// Commit to the spec's git repository after every change.
    #[serde(default = "yes")]
    pub auto_commit: bool,
}

fn yes() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Settings { auto_commit: true }
    }
}

/// The spec `SPECPNT_SPEC` names. Tests in this process do not read it, so
/// the person's own setting cannot point them at their spec (family rule).
pub fn named_spec() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    std::env::var_os("SPECPNT_SPEC").map(PathBuf::from)
}

impl Home {
    pub fn at(dir: impl Into<PathBuf>) -> Home {
        Home { dir: dir.into() }
    }

    pub fn meta_dir(&self) -> PathBuf {
        self.dir.join(META_DIR)
    }

    pub fn db_path(&self) -> PathBuf {
        self.meta_dir().join("specpnt.sqlite3")
    }

    pub fn journal_path(&self) -> PathBuf {
        self.meta_dir().join("journal.jsonl")
    }

    pub fn manifest_path(&self) -> PathBuf {
        self.meta_dir().join("manifest.json")
    }

    pub fn settings_path(&self) -> PathBuf {
        self.meta_dir().join("settings.json")
    }

    pub fn exists(&self) -> bool {
        self.meta_dir().is_dir()
    }

    /// The spec folder is its own git repository.
    pub fn is_git(&self) -> bool {
        self.dir.join(".git").exists()
    }

    /// The project the spec belongs to: the folder holding `spec/`.
    pub fn project_dir(&self) -> Option<PathBuf> {
        self.dir.parent().map(Path::to_path_buf)
    }

    pub fn settings(&self) -> Result<Settings> {
        match fs::read_to_string(self.settings_path()) {
            Ok(text) => serde_json::from_str(&text).with_context(|| format!("in {}", self.settings_path().display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(error) => Err(error.into()),
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        let mut text = serde_json::to_string_pretty(settings)?;
        text.push('\n');
        fs::write(self.settings_path(), text)?;
        Ok(())
    }

    /// The spec for a working folder: `explicit` when given (or
    /// `SPECPNT_SPEC`); otherwise the nearest folder, from `start` upward,
    /// that is a spec or holds one at `spec/`.
    pub fn find(explicit: Option<&Path>, start: &Path) -> Result<Home> {
        let explicit = explicit.map(Path::to_path_buf).or_else(named_spec);
        if let Some(dir) = explicit {
            let home = Home::at(dir);
            if !home.exists() {
                bail!(
                    "{} is not a spec (it has no {META_DIR}/ folder): run `specpnt init` in its project",
                    home.dir.display()
                );
            }
            return Ok(home);
        }
        for dir in start.ancestors() {
            for candidate in [dir.to_path_buf(), dir.join("spec")] {
                let home = Home::at(candidate);
                if home.exists() {
                    return Ok(home);
                }
            }
        }
        bail!(
            "there is no spec here or above {}: run `specpnt init` in the project folder, or pass --spec DIR",
            start.display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spec_is_found_from_inside_the_project_and_inside_the_spec() {
        let root = std::env::temp_dir().join(format!("specpnt-home-{}", crate::store::random_tag()));
        let spec = root.join("spec");
        fs::create_dir_all(spec.join(META_DIR)).unwrap();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        assert_eq!(Home::find(None, &root.join("src/deep")).unwrap().dir, spec);
        assert_eq!(Home::find(None, &spec).unwrap().dir, spec);
        assert!(Home::find(Some(&root.join("src")), &root).is_err());
        assert!(Home::at(&spec).settings().unwrap().auto_commit);
        fs::remove_dir_all(root).ok();
    }
}
