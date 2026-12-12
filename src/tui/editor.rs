//! Handing text to the person's own editor and taking back what was saved.
//! specpnt has no text editor of its own: `e` or `a` in the viewer opens
//! `$VISUAL` or `$EDITOR` on a small form holding the item. (VIEW-002)
//!
//! The editor is run through the shell, as git runs it, so the variable can
//! hold a program with its arguments (`code --wait`), a quoted path with
//! spaces in it, or a script such as the `code.cmd` VS Code installs on
//! Windows.
//!
//! The file sits in the system's temporary folder while the editor is open,
//! readable only by its owner where the system allows it. It is removed as
//! soon as what it holds is in hand, or when it holds nothing new. Text an
//! editor saved is never thrown away: a file specpnt cannot read stays
//! where it is, and the person is told where.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicU32, Ordering};

/// What came of opening the editor.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The editor ended well, and the file held this.
    Saved(String),
    /// The editor ended with an error after the file was changed: what the
    /// file held, and what went wrong. Vim's `:cq` ends this way on
    /// purpose, and some editors do it by accident (the `vi` of macOS after
    /// any mistyped command), so only the person can say which it was.
    SavedThenFailed { text: String, error: String },
    /// Nothing came back, and why. A message of several lines names a file
    /// that was kept.
    Failed(String),
}

/// The editor to run, from `$VISUAL`, then `$EDITOR`, then the one every
/// system has. Whichever it is, it is a line for the shell.
pub fn chosen(var: &dyn Fn(&str) -> Option<String>) -> String {
    for name in ["VISUAL", "EDITOR"] {
        if let Some(value) = var(name)
            && !value.trim().is_empty()
        {
            return value.trim().to_string();
        }
    }
    if cfg!(windows) { "notepad" } else { "vi" }.to_string()
}

/// Open `text` in the person's editor and give back what came of it. The
/// caller hands the terminal over before and takes it back after.
pub fn edit(text: &str, suffix: &str) -> Outcome {
    edit_with(&chosen(&|name| std::env::var(name).ok()), text, suffix)
}

/// Open a file of specpnt's own in the person's editor, chosen and run as
/// for `e`, and wait for it: `specpnt config edit` and `providers.ini`.
pub fn open(path: &Path) -> Result<(), String> {
    let editor = chosen(&|name| std::env::var(name).ok());
    let status = shell(&editor, path)
        .status()
        .map_err(|error| format!("cannot start a shell to run the editor: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(failure(&editor, status))
    }
}

/// Open `text` in `editor`, a line for the shell.
fn edit_with(editor: &str, text: &str, suffix: &str) -> Outcome {
    let path = scratch_path(suffix);
    if let Err(error) = write_private(&path, text) {
        let _ = fs::remove_file(&path);
        return Outcome::Failed(error);
    }
    let status = match shell(editor, &path).status() {
        Ok(status) => status,
        Err(error) => {
            let _ = fs::remove_file(&path);
            return Outcome::Failed(format!("cannot start a shell to run the editor: {error}"));
        }
    };
    let outcome = match (status.success(), fs::read_to_string(&path)) {
        (true, Ok(saved)) => Outcome::Saved(saved),
        (false, Ok(saved)) if saved == text => {
            Outcome::Failed(format!("{}; nothing was changed", failure(editor, status)))
        }
        (false, Ok(saved)) => Outcome::SavedThenFailed {
            text: saved,
            error: format!("the editor {editor} ended with an error"),
        },
        (_, Err(error)) if error.kind() == ErrorKind::NotFound => {
            Outcome::Failed("the editor left no file behind; nothing was changed".to_string())
        }
        (_, Err(error)) => {
            // The person's text is in the file, in a form specpnt cannot
            // read (an editor set to save in another encoding): it stays.
            return Outcome::Failed(format!(
                "cannot read what the editor saved:\n{error}\nso nothing was changed. The file is kept at\n{}",
                path.display()
            ));
        }
    };
    // What the file held is in hand, or it held nothing new: either way it
    // must not stay behind in a temporary folder.
    let _ = fs::remove_file(&path);
    outcome
}

/// `sh -c '<editor> "$@"' <editor> <path>`, as git does it: the path is the
/// shell's first argument, so nothing in it is read as shell syntax.
#[cfg(not(windows))]
fn shell(editor: &str, path: &Path) -> Command {
    // In tests, by its full path: PATH there names only stand-ins.
    let sh = if cfg!(test) { "/bin/sh" } else { "sh" };
    let mut command = Command::new(sh);
    command.arg("-c").arg(format!("{editor} \"$@\"")).arg(editor).arg(path);
    confine(&mut command);
    command
}

/// Tests run the shell confined, as every program they start (family rule).
fn confine(command: &mut Command) {
    #[cfg(test)]
    crate::git::sandbox::confine_here(command);
    let _ = command;
}

/// `cmd /S /C "<editor> "<path>""`. With `/S`, cmd drops the outer quotes
/// and runs what is between them as it stands, so quotes inside (a path
/// with spaces) are kept. A Windows path cannot hold a quote itself. The
/// line is passed as written: Rust's own quoting is for programs, and cmd
/// reads its line differently.
#[cfg(windows)]
fn shell(editor: &str, path: &Path) -> Command {
    use std::os::windows::process::CommandExt;

    let cmd = std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into());
    let mut command = Command::new(cmd);
    command.raw_arg(format!("/S /C \"{editor} \"{}\"\"", path.display()));
    confine(&mut command);
    command
}

/// Why the editor ended badly, as far as the shell says. `sh` ends with 126
/// or 127 when it cannot run the editor at all. `cmd` ends with 1 then, as
/// many editors do on an error of their own, so on Windows the message
/// allows for both.
fn failure(editor: &str, status: ExitStatus) -> String {
    if cfg!(windows) {
        format!("the editor {editor} would not start or ended with an error")
    } else if matches!(status.code(), Some(126 | 127)) {
        format!("cannot start the editor {editor}: set $VISUAL or $EDITOR")
    } else {
        format!("the editor {editor} ended with an error")
    }
}

/// A fresh name in the temporary folder: the process and a counter make it
/// unique, and the ending tells the editor what the text is.
fn scratch_path(suffix: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("specpnt-{}-{n}{suffix}", std::process::id()))
}

/// Make the file new (never replacing one), readable only by its owner on
/// systems that have owners, and write `text` to it.
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file: File = options
        .open(path)
        .map_err(|error| format!("cannot make a file for the editor: {error}"))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.flush())
        .map_err(|error| format!("cannot write the file for the editor: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editor_comes_from_visual_then_editor_and_keeps_its_arguments() {
        let both = |name: &str| match name {
            "VISUAL" => Some("code --wait".to_string()),
            "EDITOR" => Some("nvim".to_string()),
            _ => None,
        };
        assert_eq!(chosen(&both), "code --wait");
        let editor = |name: &str| (name == "EDITOR").then(|| "nvim".to_string());
        assert_eq!(chosen(&editor), "nvim");
        let blank = |name: &str| (name == "VISUAL").then(|| "  ".to_string());
        assert!(["vi", "notepad"].contains(&chosen(&blank).as_str()));
    }

    #[test]
    fn a_scratch_file_is_new_each_time() {
        assert_ne!(scratch_path(".md"), scratch_path(".md"));
    }

    /// A folder of its own for one test, with a space in its name so that
    /// every editor below is started from a path that needs quoting.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let path = std::env::temp_dir().join(format!("specpnt editor {name} {}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Folder(path)
        }

        /// An editor for the tests: a script that puts `saved` in the file
        /// it is given (or leaves it alone, for `None`), then ends with
        /// `status`. The line names it as an author would, quoted.
        fn editor(&self, saved: Option<&[u8]>, status: i32) -> String {
            let source = self.0.join("saved");
            if let Some(bytes) = saved {
                fs::write(&source, bytes).unwrap();
            }
            if cfg!(windows) {
                let copy = match saved {
                    Some(_) => format!("@copy /Y \"{}\" %1 >nul\r\n", source.display()),
                    None => String::new(),
                };
                let script = self.0.join("editor.cmd");
                fs::write(&script, format!("{copy}@exit /b {status}\r\n")).unwrap();
                format!("\"{}\"", script.display())
            } else {
                let copy = match saved {
                    Some(_) => format!("/bin/cp '{}' \"$1\"\n", source.display()),
                    None => String::new(),
                };
                let script = self.0.join("editor.sh");
                fs::write(&script, format!("{copy}exit {status}\n")).unwrap();
                format!("/bin/sh '{}'", script.display())
            }
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The scratch files of this process still in the temporary folder.
    fn left_behind(suffix: &str) -> usize {
        let start = format!("specpnt-{}-", std::process::id());
        fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                name.starts_with(&start) && name.ends_with(suffix)
            })
            .count()
    }

    #[test]
    fn what_the_editor_saves_comes_back_and_the_file_goes() {
        let folder = Folder::new("saves");
        let editor = folder.editor(Some("She fell.\n".as_bytes()), 0);
        let outcome = edit_with(&editor, "", ".saves");
        assert_eq!(outcome, Outcome::Saved("She fell.\n".to_string()));
        assert_eq!(left_behind(".saves"), 0);
    }

    #[test]
    fn an_editor_that_fails_after_saving_hands_back_what_it_saved() {
        let folder = Folder::new("fails after saving");
        let editor = folder.editor(Some("An hour of work.\n".as_bytes()), 1);
        let outcome = edit_with(&editor, "", ".fails");
        let Outcome::SavedThenFailed { text, error } = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(text, "An hour of work.\n");
        assert!(error.contains("ended with an error"), "{error}");
        assert_eq!(left_behind(".fails"), 0);
    }

    #[test]
    fn an_editor_that_fails_without_saving_changes_nothing() {
        let folder = Folder::new("fails");
        let editor = folder.editor(None, 1);
        let outcome = edit_with(&editor, "As it was.\n", ".unsaved");
        let Outcome::Failed(error) = outcome else {
            panic!("{outcome:?}")
        };
        assert!(error.ends_with("nothing was changed"), "{error}");
        assert_eq!(left_behind(".unsaved"), 0);
    }

    #[test]
    fn an_editor_that_is_not_there_is_named() {
        let outcome = edit_with("specpnt-no-such-editor --wait", "As it was.\n", ".missing");
        let Outcome::Failed(error) = outcome else {
            panic!("{outcome:?}")
        };
        let said = if cfg!(windows) {
            "the editor specpnt-no-such-editor --wait would not start"
        } else {
            "cannot start the editor specpnt-no-such-editor --wait"
        };
        assert!(error.starts_with(said), "{error}");
        assert_eq!(left_behind(".missing"), 0);
    }

    #[test]
    fn text_the_editor_saved_that_cannot_be_read_is_kept_and_its_place_named() {
        let folder = Folder::new("unreadable");
        // Not UTF-8: as an editor set to save Windows-1252 would write "café".
        let editor = folder.editor(Some(b"caf\xe9\n"), 0);
        let outcome = edit_with(&editor, "", ".unreadable");
        let Outcome::Failed(said) = outcome else {
            panic!("{outcome:?}")
        };
        let kept = PathBuf::from(said.lines().last().unwrap());
        assert_eq!(fs::read(&kept).unwrap(), b"caf\xe9\n", "{said}");
        fs::remove_file(kept).unwrap();
    }
}
