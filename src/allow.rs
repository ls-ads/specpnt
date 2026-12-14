//! Which specs let an agent's granted powers take effect: the per-user half
//! of a grant (convention 8.3). `specpnt mcp --allow-content` is honoured
//! only when this file, outside any project, also allows `content` for that
//! spec; otherwise the server refuses to start and names both halves.
//!
//! The file is `allow.ini` in the per-user config folder the operating
//! system reports: on Windows the roaming application data folder from the
//! registry, on Linux and macOS the account's home from the user database. No environment variable moves it, `SPECPNT_HOME`,
//! `APPDATA`, `XDG_CONFIG_HOME` and `HOME` included, because a project's
//! MCP registration can set those for the server it starts (convention 8.9).
//! Each is asked with the system's own tool, so no dependency or `unsafe`
//! code is added for it.
//!
//! ```ini
//! [C:/Users/me/Projects/thing/spec]
//! allow = content write
//! ```

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, anyhow, bail};

/// Powers that need the per-user half: every power (family choice C5).
pub const POWERS: &[&str] = &["content", "write", "accept", "push"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// The spec folder, with forward slashes.
    pub spec: String,
    pub allow: Vec<String>,
    /// Powers on by default that the person turned off for this spec
    /// (convention A20). No agent lifts them.
    pub deny: Vec<String>,
}

/// The powers an agent has without any grant (convention A20). Content is
/// not among them: it is granted by the launch flag and the allowance.
pub const ON_BY_DEFAULT: &[&str] = &["write", "accept", "push"];

/// The OS's per-user config folder for specpnt, ignoring every
/// environment variable. It fails closed: when the operating system gives
/// no usable answer, no allowance is honoured, and the error says why.
/// Nothing falls back to `APPDATA`, `HOME` or `XDG_CONFIG_HOME`.
pub fn dir() -> Result<PathBuf> {
    // Tests in this process never reach the person's own allowance (family
    // rule): a folder of the tests' own, compiled out of every other build.
    if let Some(home) = crate::folders::tests_home() {
        return Ok(home.join("specpnt"));
    }
    // Tests run the binary against a folder of their own. Only a debug
    // build reads this; `cargo install` builds release, which never does.
    #[cfg(debug_assertions)]
    if let Some(home) = std::env::var_os("SPECPNT_TEST_OS_HOME") {
        return Ok(PathBuf::from(home).join("specpnt"));
    }
    from_answer(os::config_base())
}

/// The allowance folder from the operating system's answer: refused,
/// saying why, when there is no answer or it is not absolute.
fn from_answer(answer: Result<PathBuf, String>) -> Result<PathBuf> {
    match answer {
        Ok(base) if base.is_absolute() => Ok(base.join("specpnt")),
        Ok(base) => bail!(
            "the per-user config folder the operating system reported, `{}`, is not absolute, so no agent \
             allowance is honoured",
            base.display()
        ),
        Err(why) => bail!("cannot find the per-user config folder ({why}), so no agent allowance is honoured"),
    }
}

/// The folder the operating system named, if it exists: a folder that
/// does not is no answer to trust (convention A12).
fn existing(path: PathBuf, what: &str) -> Result<PathBuf, String> {
    if path.is_dir() {
        Ok(path)
    } else {
        Err(format!("{what} `{}` does not exist", path.display()))
    }
}

/// Asking the operating system, without `unsafe` code (the crate forbids
/// it) and without a dependency: each system's own tool, run by its
/// absolute path so that `PATH` cannot substitute another, or the account
/// database read directly.
#[cfg(windows)]
mod os {
    use std::{path::PathBuf, process::Command};

    /// The roaming application data folder, as Explorer records it for this
    /// account. A project cannot set the registry the way it can set the
    /// environment of the server it starts. "Shell Folders" holds it
    /// already expanded; "User Shell Folders" would need `%USERPROFILE%`
    /// expanded from the environment, so a value with `%` is refused.
    pub fn config_base() -> Result<PathBuf, String> {
        let output = Command::new(r"C:\Windows\System32\reg.exe")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Shell Folders",
                "/v",
                "AppData",
            ])
            .output()
            .map_err(|e| format!("cannot run reg.exe: {e}"))?;
        if !output.status.success() {
            return Err("reg.exe found no AppData shell folder".into());
        }
        from_reg(&output.stdout)
    }

    /// The AppData folder in what reg.exe printed.
    pub fn from_reg(stdout: &[u8]) -> Result<PathBuf, String> {
        // reg.exe writes in the console's code page, not UTF-8. Rather than
        // guess it and perhaps resolve a different folder, a path with
        // other than ASCII in it fails closed (convention A12).
        if !stdout.is_ascii() {
            return Err(
                "reg.exe gave a path with characters other than ASCII, which specpnt cannot read surely".into(),
            );
        }
        let value = String::from_utf8_lossy(stdout)
            .lines()
            .find_map(|line| line.trim().split_once("REG_SZ").map(|(_, v)| v.trim().to_string()))
            .ok_or("reg.exe gave no AppData value")?;
        if value.is_empty() || value.contains('%') {
            return Err(format!("the AppData shell folder is `{value}`, not an expanded path"));
        }
        super::existing(PathBuf::from(value), "the AppData shell folder")
    }
}

#[cfg(target_os = "linux")]
mod os {
    use std::{fs, os::unix::fs::MetadataExt, path::PathBuf, process::Command};

    /// The home field of a passwd line for `uid`.
    fn home_in(text: &str, uid: &str) -> Option<PathBuf> {
        text.lines().find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.len() >= 7 && fields[2] == uid && fields[5].starts_with('/')).then(|| PathBuf::from(fields[5]))
        })
    }

    /// The home of the user this process runs as (`/proc/self` belongs to
    /// that user): from `getent`, which also knows directory users (LDAP,
    /// SSSD), at its usual place or NixOS's, else from `/etc/passwd`.
    pub fn config_base() -> Result<PathBuf, String> {
        let uid = fs::metadata("/proc/self")
            .map_err(|e| format!("cannot read /proc/self: {e}"))?
            .uid()
            .to_string();
        for getent in ["/usr/bin/getent", "/run/current-system/sw/bin/getent"] {
            if let Ok(output) = Command::new(getent).args(["passwd", &uid]).output()
                && output.status.success()
                && let Some(home) = home_in(&String::from_utf8_lossy(&output.stdout), &uid)
            {
                return Ok(super::existing(home, "the home folder")?.join(".config"));
            }
        }
        let passwd = fs::read_to_string("/etc/passwd").map_err(|e| format!("cannot read /etc/passwd: {e}"))?;
        let home = home_in(&passwd, &uid).ok_or_else(|| format!("neither getent nor /etc/passwd knows user {uid}"))?;
        Ok(super::existing(home, "the home folder")?.join(".config"))
    }
}

#[cfg(target_os = "macos")]
mod os {
    use std::{path::PathBuf, process::Command};

    fn run(program: &str, args: &[&str]) -> Result<String, String> {
        let output = Command::new(program)
            .args(args)
            .output()
            .map_err(|e| format!("cannot run {program}: {e}"))?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            Err(format!("{program} failed"))
        }
    }

    /// The account's home in Directory Services, found by this process's
    /// user ID.
    pub fn config_base() -> Result<PathBuf, String> {
        let uid = run("/usr/bin/id", &["-u"])?.trim().to_string();
        let found = run("/usr/bin/dscl", &[".", "-search", "/Users", "UniqueID", &uid])?;
        let name = found
            .split_whitespace()
            .next()
            .ok_or_else(|| format!("dscl knows no user {uid}"))?
            .to_string();
        let home = run(
            "/usr/bin/dscl",
            &[".", "-read", &format!("/Users/{name}"), "NFSHomeDirectory"],
        )?;
        let home = home.split_once(':').map(|(_, h)| h.trim()).unwrap_or_default();
        if home.starts_with('/') {
            Ok(super::existing(PathBuf::from(home), "the home folder")?.join("Library/Application Support"))
        } else {
            Err(format!("dscl gave no home for {name}"))
        }
    }
}

/// Elsewhere there is no OS-reported folder this build knows how to ask
/// for, so no power that needs the per-user half can be allowed.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod os {
    pub fn config_base() -> Result<std::path::PathBuf, String> {
        Err("this build does not know how to ask this operating system".into())
    }
}

pub fn path() -> Result<PathBuf> {
    Ok(dir()?.join("allow.ini"))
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
    load_from(&path()?)
}

fn load_from(path: &Path) -> Result<Vec<Entry>> {
    let text = match fs::read_to_string(path) {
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
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            entries.push(Entry {
                spec: section_target(section.trim()).map_err(|e| anyhow!("line {}: {e}", n + 1))?,
                allow: Vec::new(),
                deny: Vec::new(),
            });
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            bail!("line {}: expected `allow = ...` or `[spec folder]`", n + 1);
        };
        let Some(entry) = entries.last_mut() else {
            bail!("line {}: `{}` comes before any `[spec folder]`", n + 1, name.trim());
        };
        let deny = match name.trim() {
            "allow" => false,
            "deny" => true,
            _ => bail!("line {}: the settings are `allow` and `deny`", n + 1),
        };
        for power in value.split([' ', ',']).filter(|p| !p.is_empty()) {
            if deny {
                if !ON_BY_DEFAULT.contains(&power) {
                    bail!(
                        "line {}: `{power}` is not a power to deny: {}",
                        n + 1,
                        ON_BY_DEFAULT.join(", ")
                    );
                }
                entry.deny.push(power.to_string());
                continue;
            }
            if !POWERS.contains(&power) {
                bail!("line {}: `{power}` is not a power: {}", n + 1, POWERS.join(", "));
            }
            entry.allow.push(power.to_string());
        }
    }
    Ok(entries)
}

/// A section is `[spec PATH]`, the family's `[kind target]` (convention
/// A4). A kind is one lowercase word before a space; the older `[PATH]`,
/// still read, never starts that way, since a path starts with `/`, a
/// drive or a separator-bearing name. Another tool's kind is refused, not
/// skipped (convention 7.5).
fn section_target(section: &str) -> Result<String, String> {
    match section.split_once(' ') {
        Some(("spec", path)) if !path.trim().is_empty() => Ok(path.trim().to_string()),
        Some((kind, _)) if !kind.is_empty() && kind.bytes().all(|b| b.is_ascii_lowercase()) => Err(format!(
            "`[{kind} ...]` is not a section specpnt reads; it reads `[spec FOLDER]`"
        )),
        _ if !section.is_empty() => Ok(section.to_string()),
        _ => Err("an empty section; expected `[spec FOLDER]`".into()),
    }
}

pub fn write(entries: &[Entry]) -> Result<()> {
    write_to(&path()?, entries)
}

fn write_to(path: &Path, entries: &[Entry]) -> Result<()> {
    fs::create_dir_all(path.parent().context("no folder")?)?;
    let mut text = String::from(
        "# Specs on which an agent's granted powers take effect. Changed with\n\
         # `specpnt config set` and `specpnt config remove`.\n",
    );
    for e in entries {
        text.push_str(&format!("\n[spec {}]\nallow = {}\n", e.spec, e.allow.join(" ")));
        if !e.deny.is_empty() {
            text.push_str(&format!("deny = {}\n", e.deny.join(" ")));
        }
    }
    fs::write(path, text).with_context(|| format!("cannot write {}", path.display()))
}

pub fn find<'a>(entries: &'a [Entry], spec: &Path) -> Option<&'a Entry> {
    let key = key(spec);
    entries.iter().find(|e| same(&e.spec, &key))
}

/// Powers granted at launch that this spec does not allow.
pub fn missing(spec: &Path, granted: &[&str]) -> Result<Vec<String>> {
    // No power asked for, nothing to look up: a server without powers
    // starts even where the folder cannot be found.
    if granted.is_empty() {
        return Ok(Vec::new());
    }
    let entries = load()?;
    let allowed = find(&entries, spec).map(|e| e.allow.clone()).unwrap_or_default();
    Ok(granted
        .iter()
        .filter(|p| POWERS.contains(p) && !allowed.iter().any(|a| a == *p))
        .map(|p| p.to_string())
        .collect())
}

/// Set the powers allowed for a spec: the list given is the whole allowance.
/// The powers on by default that the person denied for this spec.
pub fn denied(spec: &Path) -> Result<Vec<String>> {
    let entries = load()?;
    Ok(find(&entries, spec).map(|e| e.deny.clone()).unwrap_or_default())
}

pub fn set(spec: &Path, allow: &[String]) -> Result<Entry> {
    set_in(&path()?, spec, allow)
}

/// Set what this spec denies, replacing what it denied (`none` for nothing).
pub fn set_denied(spec: &Path, deny: &[String]) -> Result<Entry> {
    let file = path()?;
    for power in deny.iter().filter(|p| *p != "none") {
        if !ON_BY_DEFAULT.contains(&power.as_str()) {
            bail!("`{power}` is not a power to deny: {}", ON_BY_DEFAULT.join(", "));
        }
    }
    let mut entries = load_from(&file)?;
    let key = key(spec);
    if !entries.iter().any(|e| same(&e.spec, &key)) {
        entries.push(Entry {
            spec: key.clone(),
            allow: Vec::new(),
            deny: Vec::new(),
        });
    }
    let entry = entries.iter_mut().find(|e| same(&e.spec, &key)).expect("just added");
    entry.deny = deny.iter().filter(|p| *p != "none").cloned().collect();
    let entry = entry.clone();
    write_to(&file, &entries)?;
    Ok(entry)
}

fn set_in(file: &Path, spec: &Path, allow: &[String]) -> Result<Entry> {
    for power in allow {
        if !POWERS.contains(&power.as_str()) {
            bail!("`{power}` is not a power: {}", POWERS.join(", "));
        }
    }
    let mut entries = load_from(file)?;
    let key = key(spec);
    let entry = match entries.iter_mut().find(|e| same(&e.spec, &key)) {
        Some(entry) => entry,
        None => {
            entries.push(Entry {
                spec: key,
                allow: Vec::new(),
                deny: Vec::new(),
            });
            entries.last_mut().expect("just pushed")
        }
    };
    entry.allow.clear();
    for power in allow {
        if !entry.allow.contains(power) {
            entry.allow.push(power.clone());
        }
    }
    let entry = entry.clone();
    write_to(file, &entries)?;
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
    /// On the three systems CI runs, the OS reports a folder.
    /// Family rule: tests in this process find the allowance, the config
    /// folder and the spec by name only inside a folder of their own.
    #[test]
    fn tests_never_reach_the_persons_own_folders() {
        let sandbox = crate::git::sandbox::home();
        assert!(sandbox.starts_with(std::env::temp_dir()), "{}", sandbox.display());
        assert!(super::path().unwrap().starts_with(&sandbox));
        assert!(crate::folders::config_dir().unwrap().starts_with(&sandbox));
        assert_eq!(crate::home::named_spec(), None);
    }

    /// The one lookup left: the OS is asked, read only, that it answers.
    #[test]
    fn the_os_reports_a_config_folder() {
        let base = super::os::config_base().expect("the OS reports a per-user config folder");
        assert!(
            base.is_absolute() && !base.to_string_lossy().contains('%'),
            "{}",
            base.display()
        );
    }

    use super::*;

    #[test]
    fn the_file_names_specs_and_their_powers_and_nothing_else() {
        let entries = parse("# hi\n[C:/p/spec]\nallow = content, write\n\n[/q/spec]\nallow = accept\n").unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].allow, vec!["content", "write"]);
        assert!(parse("[x]\nallow = everything\n").is_err());
        // The family form, the older form, and another tool's kind.
        let entries = parse("[spec C:/p/my spec]\nallow = content\n[/q/old]\nallow = write\n").unwrap();
        assert_eq!(entries[0].spec, "C:/p/my spec");
        assert_eq!(entries[1].spec, "/q/old");
        assert!(parse("[folder /q/files]\nallow = content\n").is_err());
        assert!(parse("allow = content\n").is_err());
        assert!(parse("[x]\ncolour = red\n").is_err());
    }

    /// CORE-024: the list given is the whole allowance, push included;
    /// none clears it; the file names each spec in a `[spec FOLDER]`.
    #[test]
    fn setting_powers_replaces_the_list_and_none_clears_it() {
        let home = crate::spec::tests::temp_project();
        let file = home.join("allow.ini");
        let spec = home.join("spec");
        fs::create_dir_all(&spec).unwrap();
        let powers = |list: &[&str]| list.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        set_in(&file, &spec, &powers(&["content", "write", "push"])).unwrap();
        let entries = load_from(&file).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].allow, ["content", "write", "push"]);
        set_in(&file, &spec, &powers(&["accept"])).unwrap();
        assert_eq!(load_from(&file).unwrap()[0].allow, ["accept"]);
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains(&format!("[spec {}]", key(&spec))), "{text}");
        set_in(&file, &spec, &[]).unwrap();
        assert!(load_from(&file).unwrap()[0].allow.is_empty());
        assert!(set_in(&file, &spec, &powers(&["everything"])).is_err());
        fs::remove_dir_all(home).ok();
    }

    /// SAFE-008: no answer, an answer that is not absolute, and a folder
    /// that does not exist are each refused, saying why.
    #[test]
    fn an_unusable_answer_from_the_os_is_refused_saying_why() {
        let why = |answer: Result<PathBuf, String>| format!("{:#}", from_answer(answer).unwrap_err());
        assert!(why(Err("no account".into())).contains("cannot find the per-user config folder (no account)"));
        assert!(why(Ok(PathBuf::from("relative/config"))).contains("is not absolute"));
        let gone = std::env::temp_dir().join("specpnt-no-such-folder-here");
        assert!(
            existing(gone, "the home folder")
                .unwrap_err()
                .contains("does not exist")
        );
        assert!(existing(std::env::temp_dir(), "the home folder").is_ok());
    }

    /// SAFE-008: on Windows, reg.exe's answer with other than ASCII in it,
    /// an unexpanded one, and one naming no folder are each refused.
    #[cfg(windows)]
    #[test]
    fn a_registry_answer_specpnt_cannot_read_surely_is_refused() {
        let line = |value: &str| format!("\r\n    AppData    REG_SZ    {value}\r\n").into_bytes();
        let mut accented = line("C:\\Users\\x\\AppData\\Roaming");
        accented.extend_from_slice("\u{e9}".as_bytes());
        assert!(super::os::from_reg(&accented).unwrap_err().contains("other than ASCII"));
        assert!(
            super::os::from_reg(&line("%USERPROFILE%\\AppData"))
                .unwrap_err()
                .contains("not an expanded path")
        );
        assert!(
            super::os::from_reg(&line("C:\\specpnt-no-such-folder"))
                .unwrap_err()
                .contains("does not exist")
        );
        let real = std::env::temp_dir();
        assert_eq!(super::os::from_reg(&line(&real.to_string_lossy())).unwrap(), real);
    }
}
