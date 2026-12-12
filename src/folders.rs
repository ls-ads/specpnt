//! Where specpnt keeps its own files: only `colors.ini`, in the per-user
//! config folder, as for the siblings. A spec's files live with the spec.

use std::{env, path::PathBuf};

/// In a test build, the home folder of the tests' own sandbox: lookups of
/// the person's folders go there instead, so tests in this process never
/// reach the person's allowance or config (family rule). None, and compiled
/// out, in every other build.
#[cfg(test)]
pub fn tests_home() -> Option<PathBuf> {
    Some(crate::git::sandbox::home())
}

#[cfg(not(test))]
pub fn tests_home() -> Option<PathBuf> {
    None
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(home) = tests_home() {
        return Some(home.join("specpnt"));
    }
    if let Some(dir) = env::var_os("SPECPNT_HOME") {
        return Some(PathBuf::from(dir));
    }
    if cfg!(windows) {
        env::var_os("APPDATA").map(|d| PathBuf::from(d).join("specpnt"))
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support/specpnt"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|d| d.join("specpnt"))
    }
}
