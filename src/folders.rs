//! Where specpnt keeps its own files: only `colors.ini`, in the per-user
//! config folder, as for the siblings. A spec's files live with the spec.

use std::{env, path::PathBuf};

pub fn config_dir() -> Option<PathBuf> {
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
