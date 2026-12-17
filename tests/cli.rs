//! The binary against real git: a spec is made, changed, committed, cloned
//! elsewhere and rebuilt from what was committed.

use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

/// Every program a test starts runs confined (family rule): PATH names only
/// a folder of stand-ins, and every home and config folder is inside the
/// tests' own temporary folder, so a mistake cannot reach the person's own
/// programs (a real gh, an agent host) or settings. The one real program
/// is git, reached through a stand-in that runs it by its full path.
struct Sandbox {
    home: PathBuf,
    bin: PathBuf,
}

fn sandbox() -> &'static Sandbox {
    static SANDBOX: OnceLock<Sandbox> = OnceLock::new();
    SANDBOX.get_or_init(|| {
        let root = std::env::temp_dir().join(format!("specpnt-cli-sandbox-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (home, bin) = (root.join("home"), root.join("bin"));
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&bin).unwrap();
        let exe = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(exe("git")))
            .find(|path| path.is_file())
            // On Windows, Git's cmd\\git.exe launcher finds its own sh and
            // helpers without PATH; a push to a folder needs them.
            .map(|git| {
                git.ancestors()
                    .map(|dir| dir.join("cmd").join("git.exe"))
                    .find(|path| cfg!(windows) && path.is_file())
                    .unwrap_or(git)
            })
            .expect("the tests need git");
        let source = root.join("git.rs");
        fs::write(
            &source,
            format!(
                "fn main() {{\n    let status = std::process::Command::new({git:?})\n        \
                 .args(std::env::args_os().skip(1))\n        .status()\n        .expect(\"git\");\n    \
                 std::process::exit(status.code().unwrap_or(1));\n}}\n"
            ),
        )
        .unwrap();
        build(&source, &bin.join(exe("git")));
        Sandbox { home, bin }
    })
}

/// Build a stand-in program from one Rust file. rustc runs unconfined, by
/// its full path: it only compiles, and needs the host's linker.
fn build(source: &Path, program: &Path) {
    let rustc = Path::new(env!("CARGO")).with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(&rustc)
        .arg(source)
        .arg("-o")
        .arg(program)
        .output()
        .unwrap();
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
}

/// `program`, confined to the sandbox.
fn confined(program: impl AsRef<OsStr>) -> Command {
    let sandbox = sandbox();
    let mut command = Command::new(program);
    command.env("PATH", &sandbox.bin);
    for var in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "XDG_STATE_HOME",
    ] {
        command.env(var, &sandbox.home);
    }
    command
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", sandbox.home.join(".gitconfig"))
        // The debug binary's allowance folder, unless a test names its own.
        .env("SPECPNT_TEST_OS_HOME", &sandbox.home)
        .env("VISUAL", "no-editor-in-tests")
        .env("EDITOR", "no-editor-in-tests")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("GH_TOKEN")
        .env_remove("GITHUB_TOKEN")
        .env_remove("SPECPNT_SPEC");
    command
}

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("specpnt-cli-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Folder(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn specpnt(dir: &Path, args: &[&str]) -> String {
    let output = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(dir)
        .env_remove("SPECPNT_SPEC")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "specpnt {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = confined(sandbox().bin.join(format!("git{}", std::env::consts::EXE_SUFFIX)))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn identity(dir: &Path) {
    git(dir, &["config", "user.email", "test@example.com"]);
    git(dir, &["config", "user.name", "Test"]);
}

#[test]
fn a_spec_is_committed_as_it_changes_and_a_clone_rebuilds_it() {
    let root = Folder::new("clone");
    let project = root.0.join("project");
    fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "-q"]);
    // An existing spec repository with a file of the person's own, as the
    // datapnt projects have: it is kept, and so is its remote.
    let spec = project.join("spec");
    fs::create_dir_all(spec.join("evidence")).unwrap();
    git(&spec, &["init", "-q", "-b", "main"]);
    identity(&spec);
    git(&spec, &["remote", "add", "origin", "https://example.com/spec.git"]);
    fs::write(spec.join("evidence/run.log"), "measured\n").unwrap();
    fs::write(spec.join("decisions.md"), "# Hand-written decisions\n").unwrap();

    let init = specpnt(&project, &["init", "--owner", "Andrew", "--json"]);
    assert!(init.contains("https://example.com/spec.git"), "{init}");
    assert!(
        fs::read_to_string(project.join(".gitignore"))
            .unwrap()
            .contains("/spec/")
    );

    let ops = r#"[
        {"op": "add_area", "code": "SAFE", "title": "safety"},
        {"op": "set_milestone", "id": "M0", "title": "First", "status": "current"},
        {"op": "add_requirement", "id": "SAFE-004", "area": "SAFE", "statement": "Kept.", "status": "built",
         "milestone": "M0", "note": "tests/x.rs", "said": true},
        {"op": "add_decision", "id": "D-002", "title": "Rust", "status": "accepted", "date": "2026-11-25"}
    ]"#;
    fs::write(root.0.join("load.json"), ops).unwrap();
    specpnt(
        &project,
        &[
            "apply",
            root.0.join("load.json").to_str().unwrap(),
            "-m",
            "Bring the spec in",
        ],
    );
    let added = specpnt(&project, &["req", "add", "SAFE", "Next one.", "--milestone", "M0"]);
    assert!(added.contains("SAFE-005"), "{added}");

    // The person's files are untouched until taken over.
    assert_eq!(fs::read_to_string(spec.join("evidence/run.log")).unwrap(), "measured\n");
    assert_eq!(
        fs::read_to_string(spec.join("decisions.md")).unwrap(),
        "# Hand-written decisions\n"
    );
    // Taking them over is the person's, so a script is refused (audit 6)...
    let refused = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&project)
        .env_remove("SPECPNT_SPEC")
        .args(["render", "--take-over"])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("theirs to do"));
    // ...and the person moves their file aside, so a plain render writes it.
    fs::remove_file(spec.join("decisions.md")).unwrap();
    specpnt(&project, &["render"]);
    assert!(
        fs::read_to_string(spec.join("decisions.md"))
            .unwrap()
            .contains("## D-002 — Rust")
    );

    let log = git(&spec, &["log", "--format=%s"]);
    assert!(
        log.contains("Bring the spec in") && log.contains("Add SAFE-005"),
        "{log}"
    );
    let tracked = git(&spec, &["ls-files"]);
    assert!(
        tracked.contains(".specpnt/journal.jsonl") && !tracked.contains("sqlite3"),
        "{tracked}"
    );
    assert!(!tracked.contains("evidence/run.log"));

    // Another machine: only what git holds.
    let other = root.0.join("other");
    fs::create_dir_all(&other).unwrap();
    git(&other, &["clone", "-q", spec.to_str().unwrap(), "spec"]);
    identity(&other.join("spec"));
    let listed = specpnt(&other, &["req", "list"]);
    assert!(listed.contains("SAFE-004") && listed.contains("SAFE-005"), "{listed}");
    let shown = specpnt(&other, &["show", "SAFE-004"]);
    assert!(shown.contains("[said]") && shown.contains("built"), "{shown}");

    // A change there comes back here with a pull.
    specpnt(&other, &["drop", "SAFE-005", "--reason", "not needed"]);
    git(&spec, &["pull", "-q", other.join("spec").to_str().unwrap(), "main"]);
    let back = specpnt(&project, &["req", "list", "--status", "dropped"]);
    assert!(back.contains("SAFE-005"), "{back}");
    // No errors (warnings are fine): `check` exits 0.
    specpnt(&project, &["check"]);
}

/// MCP-015, through the real start: a folder named by --spec outside the
/// working folder, a broken settings file and a journal with conflict
/// markers are named to the agent by their last part only.
#[test]
fn the_server_names_no_folder_by_its_absolute_path() {
    let here = Folder::new("paths-here");
    let elsewhere = Folder::new("paths-elsewhere");
    let absolute = |text: &str| {
        let spelt = elsewhere.0.display().to_string();
        text.contains(&spelt) || text.contains(&spelt.replace('\\', "/"))
    };
    // The texts an agent reads, decoded: JSON doubles a backslash.
    let texts = |stdout: &[u8]| -> String {
        String::from_utf8_lossy(stdout)
            .lines()
            .map(|line| {
                let reply: serde_json::Value = serde_json::from_str(line).unwrap();
                let result = &reply["result"];
                format!(
                    "{} {} {}\n",
                    result["instructions"].as_str().unwrap_or_default(),
                    result["content"][0]["text"].as_str().unwrap_or_default(),
                    result["isError"]
                )
            })
            .collect()
    };
    let replies = |output: std::process::Output| -> String {
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        texts(&output.stdout)
    };
    let hello = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}});
    let call = |name: &str| {
        serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                                               "params": {"name": name, "arguments": {}}})
    };
    let asked = elsewhere.0.to_str().unwrap();

    // No spec in the folder named.
    let out = replies(serve(
        &here.0,
        &["--spec", asked],
        &[],
        &[hello.clone(), call("status")],
    ));
    assert!(out.contains("specpnt init") && !absolute(&out), "{out}");

    // A spec there whose settings, then journal, a merge left broken.
    specpnt(&elsewhere.0, &["init", "--name", "demo"]);
    let spec = elsewhere.0.join("spec");
    let settings = spec.join(".specpnt/settings.json");
    fs::write(&settings, "{ not json").unwrap();
    let out = replies(serve(
        &here.0,
        &["--spec", spec.to_str().unwrap()],
        &[],
        &[call("show_settings")],
    ));
    assert!(
        out.contains("settings.json") && out.contains("true") && !absolute(&out),
        "{out}"
    );
    fs::remove_file(&settings).unwrap();
    // The journal is broken while the server runs: a later call reads it.
    use std::io::{BufRead, Write};
    let mut child = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&here.0)
        .args(["mcp", "--spec", spec.to_str().unwrap()])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut ask = move |request: &serde_json::Value| {
        writeln!(stdin, "{request}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        texts(line.as_bytes())
    };
    assert!(ask(&call("status")).contains("false"));
    let journal = spec.join(".specpnt/journal.jsonl");
    let mut lines = fs::read_to_string(&journal).unwrap();
    lines.push_str("<<<<<<< ours\n");
    fs::write(&journal, lines).unwrap();
    let text = ask(&call("status"));
    drop(ask);
    child.wait().unwrap();
    assert!(text.contains("conflict markers") && !absolute(&text), "{text}");

    // Broken before the start, the server still starts (A17): status
    // answers what to do, every other tool fails with it, no folder named,
    // and nothing in the spec is written.
    let files = |dir: &Path| -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    found.push((path.clone(), fs::read(&path).unwrap()));
                }
            }
        }
        found.sort();
        found
    };
    // As a fresh clone holds it: the database is not committed.
    let without_database = || {
        for entry in fs::read_dir(spec.join(".specpnt")).unwrap() {
            let path = entry.unwrap().path();
            if path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("specpnt.sqlite3")
            {
                fs::remove_file(path).unwrap();
            }
        }
    };
    let broken_start = |what: &str| {
        without_database();
        let before = files(&spec);
        let out = replies(serve(
            &here.0,
            &["--spec", spec.to_str().unwrap(), "--allow-write"],
            &[],
            &[hello.clone(), call("status"), call("list_requirements")],
        ));
        // The instructions hold line breaks of their own: the two calls answer last.
        let lines: Vec<&str> = out.lines().collect();
        let (status, other) = (lines[lines.len() - 2], lines[lines.len() - 1]);
        assert!(out.contains("No spec is open") && out.contains(what), "{out}");
        assert!(status.contains(what) && status.ends_with("false"), "{out}");
        assert!(other.contains(what) && other.ends_with("true"), "{out}");
        assert!(files(&spec) == before, "the spec was written: {what}");
        assert!(!absolute(&out), "{out}");
    };
    broken_start("conflict markers");
    // The journal mended, the settings broken.
    let mended: String = fs::read_to_string(&journal)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with("<<<<<<<"))
        .map(|l| format!("{l}\n"))
        .collect();
    fs::write(&journal, mended).unwrap();
    fs::write(&settings, "{ not json").unwrap();
    broken_start("settings.json");
}

/// SAFE-007: the viewer records its changes as the person's, so `specpnt`
/// without a terminal for its input and output does not start it.
#[test]
fn the_viewer_does_not_start_without_a_terminal() {
    let root = Folder::new("viewer");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let output = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&root.0)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("needs a terminal for its input and output"), "{said}");
}

/// Convention 3.2: the bare tool opens the viewer and there is no `view`
/// command; `specpnt view` is refused like any unknown command. The bare
/// command still reaches the viewer, which a terminal lets start
/// (main's viewer_may_start test) and its absence stops.
#[test]
fn there_is_no_view_command_and_the_bare_tool_opens_the_viewer() {
    let root = Folder::new("no-view");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let refused = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&root.0)
        .arg("view")
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(2));
    let said = String::from_utf8_lossy(&refused.stderr);
    assert!(said.contains("unrecognized subcommand 'view'"), "{said}");
    assert!(!specpnt(&root.0, &["--help"]).contains("\n  view "));
    let bare = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&root.0)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&bare.stderr).contains("the viewer needs a terminal"));
}

#[test]
fn the_mcp_server_answers_on_stdio() {
    let root = Folder::new("mcp");
    specpnt(&root.0, &["init", "--name", "demo"]);
    specpnt(&root.0, &["area", "add", "CORE", "--title", "the core"]);
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"add_requirement","arguments":{"area":"CORE","statement":"One."}}}"#,
        "\n"
    );
    let mut child = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&root.0)
        .args(["mcp"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.contains("CORE-001"), "{text}");
    let history = specpnt(&root.0, &["log", "CORE-001"]);
    assert!(history.contains("mcp"), "{history}");
}

/// Convention A17: with no spec found the server still starts; `status`
/// and every tool answer one sentence naming `specpnt init`, and nothing
/// is written.
#[test]
fn the_mcp_server_starts_where_there_is_no_spec() {
    let root = Folder::new("mcp-none");
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"status","arguments":{}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"add_requirement","arguments":{"area":"CORE","statement":"One."}}}"#,
        "\n"
    );
    let mut child = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&root.0)
        .env_remove("SPECPNT_SPEC")
        .args(["mcp", "--allow-write"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(replies.len(), 4);
    assert!(
        replies[0]["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("specpnt init")
    );
    assert!(replies[1]["result"]["tools"].as_array().unwrap().len() > 30);
    for (reply, failed) in [(&replies[2], false), (&replies[3], true)] {
        let text = reply["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("run `specpnt init`"), "{text}");
        assert_eq!(reply["result"]["isError"], failed);
    }
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 0, "nothing is written");
}

/// The list line shows a standing slot where a milestone would go, and
/// `--open` leaves a standing requirement out.
#[test]
fn a_standing_requirement_is_shown_but_not_open() {
    let root = Folder::new("standing");
    specpnt(&root.0, &["init", "--name", "demo"]);
    specpnt(&root.0, &["area", "add", "CORE", "--title", "the core"]);
    specpnt(
        &root.0,
        &[
            "req",
            "add",
            "CORE",
            "Reads well.",
            "--placement",
            "always",
            "--priority",
            "must",
        ],
    );
    specpnt(&root.0, &["accept", "CORE-001"]);
    let all = specpnt(&root.0, &["req", "list"]);
    assert!(all.contains("must@always"), "{all}");
    let open = specpnt(&root.0, &["req", "list", "--open"]);
    assert!(!open.contains("CORE-001"), "{open}");
    let status = specpnt(&root.0, &["status"]);
    assert!(status.contains("1 accepted of which 1 standing"), "{status}");
}

#[test]
fn a_removal_spelt_in_another_case_does_not_block_commits() {
    let root = Folder::new("case");
    let spec = root.0.join("spec");
    fs::create_dir_all(spec.join("evidence")).unwrap();
    git(&spec, &["init", "-q", "-b", "main"]);
    identity(&spec);
    fs::write(spec.join("evidence/README.md"), "the person's own\n").unwrap();
    git(&spec, &["add", "evidence/README.md"]);
    git(&spec, &["commit", "-q", "-m", "evidence"]);
    specpnt(&root.0, &["init"]);
    // As an older specpnt left it: a removed lowercase file whose name, on
    // Windows and macOS, is also the tracked README.md.
    let manifest = spec.join(".specpnt/manifest.json");
    let mut value: serde_json::Value = serde_json::from_str(&fs::read_to_string(&manifest).unwrap()).unwrap();
    value["removed"] = serde_json::json!(["evidence/readme.md"]);
    fs::write(&manifest, value.to_string()).unwrap();
    let added = specpnt(&root.0, &["area", "add", "CORE", "--title", "the core"]);
    assert!(added.contains("committed"), "{added}");
    assert_eq!(
        fs::read_to_string(spec.join("evidence/README.md")).unwrap(),
        "the person's own\n"
    );
    assert!(git(&spec, &["status", "--porcelain"]).trim().is_empty());
}

/// A power granted at launch takes effect only when the person also allowed
/// it for that spec, outside the project; otherwise the server will not start.
#[test]
fn a_power_needs_both_the_launch_flag_and_the_per_user_allowance() {
    let root = Folder::new("cogrant");
    let project = root.0.join("project");
    fs::create_dir_all(&project).unwrap();
    let config = root.0.join("config");
    let home = root.0.join("home");
    specpnt(&project, &["init", "--name", "demo"]);
    let start = |args: &[&str]| {
        let mut child = confined(env!("CARGO_BIN_EXE_specpnt"))
            .current_dir(&project)
            .env_remove("SPECPNT_SPEC")
            // Where the allowance would be if the environment could move
            // it: a project's .mcp.json can set these, so they are ignored.
            .env("APPDATA", &home)
            .env("XDG_CONFIG_HOME", &home)
            .env("HOME", &home)
            .env("SPECPNT_TEST_OS_HOME", &config)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                concat!(
                    r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
                    "\n",
                    r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"show","arguments":{"key":"README"}}}"#,
                    "\n"
                )
                .as_bytes(),
            )
            .unwrap();
        child.wait_with_output().unwrap()
    };
    // Granted at launch but not allowed for this spec: the server starts
    // without the power (A19, MCP-016: the flags are a ceiling), says so in
    // its instructions, and refuses the call naming both halves.
    let withheld = start(&["mcp", "--allow-content"]);
    assert!(
        withheld.status.success(),
        "{}",
        String::from_utf8_lossy(&withheld.stderr)
    );
    let text = String::from_utf8_lossy(&withheld.stdout);
    assert!(
        text.contains("not allowed for this spec") && text.contains("specpnt config set"),
        "{text}"
    );
    assert!(
        text.contains("isError\":true") && !text.contains(r#"\"kind\":\"document\""#),
        "{text}"
    );

    // An allow.ini where the environment points is not honoured (8.9).
    for planted in [
        home.join("specpnt"),
        home.join(".config/specpnt"),
        home.join("Library/Application Support/specpnt"),
    ] {
        fs::create_dir_all(&planted).unwrap();
        let spec = fs::canonicalize(project.join("spec")).unwrap();
        let spec = spec.to_string_lossy().replace('\\', "/");
        let spec = spec.strip_prefix("//?/").unwrap_or(&spec).to_string();
        fs::write(planted.join("allow.ini"), format!("[{spec}]\nallow = content\n")).unwrap();
    }
    let planted = String::from_utf8_lossy(&start(&["mcp", "--allow-content"]).stdout).to_string();
    assert!(
        planted.contains("isError\":true") && !planted.contains(r#"\"kind\":\"document\""#),
        "{planted}"
    );

    // The person allows it (`config set` asks on a terminal; a test writes the file).
    let dir = config.join("specpnt");
    fs::create_dir_all(&dir).unwrap();
    let spec = fs::canonicalize(project.join("spec")).unwrap();
    let spec = spec.to_string_lossy().replace('\\', "/");
    let spec = spec.strip_prefix("//?/").unwrap_or(&spec).to_string();
    fs::write(dir.join("allow.ini"), format!("[{spec}]\nallow = content\n")).unwrap();
    let served = start(&["mcp", "--allow-content"]);
    assert!(served.status.success(), "{}", String::from_utf8_lossy(&served.stderr));
    let text = String::from_utf8_lossy(&served.stdout);
    assert!(
        text.contains(r#"\"kind\":\"document\""#) && text.contains("isError\":false"),
        "{text}"
    );
}

/// A19, MCP-016: one registration, the same command and flags, serves
/// every project. Each server opens the spec at or above the folder it
/// starts in and has only the powers that spec's allowance gives, so an
/// agent in one project never reads another's spec; a project without a
/// spec still starts, and a push power with no remote is withheld, not a
/// refusal to start.
#[test]
fn one_registration_serves_each_project_with_its_own_allowance() {
    let root = Folder::new("once");
    let config = root.0.join("config");
    let (a, b, none) = (root.0.join("alpha"), root.0.join("beta"), root.0.join("empty"));
    for dir in [&a, &b, &none] {
        fs::create_dir_all(dir).unwrap();
    }
    specpnt(&a, &["init", "--name", "alpha"]);
    specpnt(&b, &["init", "--name", "beta"]);
    specpnt(
        &a,
        &[
            "document",
            "set",
            "vision",
            "--title",
            "Vision",
            "--body",
            "Alpha's own words.",
        ],
    );
    specpnt(
        &b,
        &[
            "document",
            "set",
            "vision",
            "--title",
            "Vision",
            "--body",
            "Beta's own words.",
        ],
    );
    let key = |project: &Path| {
        let spec = fs::canonicalize(project.join("spec")).unwrap();
        let spec = spec.to_string_lossy().replace('\\', "/");
        spec.strip_prefix("//?/").unwrap_or(&spec).to_string()
    };
    fs::create_dir_all(config.join("specpnt")).unwrap();
    fs::write(
        config.join("specpnt/allow.ini"),
        format!("[spec {}]\nallow = content write push\n", key(&a)),
    )
    .unwrap();
    // The one registration: the same command wherever it starts.
    let registration = ["mcp", "--allow-content", "--allow-write", "--allow-push"];
    let serve = |folder: &Path| -> String {
        let mut child = confined(env!("CARGO_BIN_EXE_specpnt"))
            .current_dir(folder)
            .env_remove("SPECPNT_SPEC")
            .env("SPECPNT_TEST_OS_HOME", &config)
            .args(registration)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                concat!(
                    r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}"#,
                    "\n",
                    r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"show","arguments":{"key":"vision"}}}"#,
                    "\n",
                    r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"set_document","arguments":{"slug":"vision","title":"Vision","body":"Changed.","message":"m"}}}"#,
                    "\n"
                )
                .as_bytes(),
            )
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).to_string()
    };
    // Alpha allows content and write: it reads and changes its own spec,
    // and push, with no remote, is withheld and said.
    let deep = a.join("src/deep");
    fs::create_dir_all(&deep).unwrap();
    let alpha = serve(&deep);
    assert!(
        alpha.contains("Alpha's own words.") && !alpha.contains("Beta's"),
        "{alpha}"
    );
    assert!(alpha.contains("push") && alpha.contains("no remote"), "{alpha}");
    // Beta has set nothing: the same registration gets the defaults there
    // (A20): it writes to beta's own spec but reads no text, and alpha's
    // spec is not touched from beta.
    let alpha_before = specpnt(&a, &["show", "vision"]);
    let beta = serve(&b);
    assert!(
        !beta.contains("own words.") && beta.contains("not allowed for this spec"),
        "{beta}"
    );
    assert!(specpnt(&b, &["show", "vision"]).contains("Changed."));
    assert_eq!(specpnt(&a, &["show", "vision"]), alpha_before);
    // No spec here or above: it starts and names `specpnt init`.
    let empty = serve(&none);
    assert!(empty.contains("specpnt init"), "{empty}");
}

/// A20: write, accept and push are on with no flag and no allowance;
/// content stays off until granted by both. `--deny-POWER` at launch and
/// `deny` in the person's allowance turn a power off, a launch flag does
/// not lift the person's denial, no tool reaches the allowance, and the CLI
/// run by a script is held to the denial too.
#[test]
fn write_and_accept_are_on_by_default_and_a_denial_holds() {
    let root = Folder::new("defaults");
    let project = root.0.join("project");
    fs::create_dir_all(&project).unwrap();
    let config = root.0.join("config");
    specpnt(&project, &["init", "--name", "demo"]);
    specpnt(&project, &["area", "add", "SAFE", "--title", "safety"]);
    for statement in ["One.", "Two.", "Three."] {
        specpnt(&project, &["req", "add", "SAFE", statement]);
    }
    specpnt(
        &project,
        &[
            "document",
            "set",
            "vision",
            "--title",
            "Vision",
            "--body",
            "Secret words.",
        ],
    );
    let env = [("SPECPNT_TEST_OS_HOME", config.as_path())];
    let initialize = || {
        serde_json::json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                           "params": {"protocolVersion": "2025-11-25"}})
    };
    let failed = |answer: &serde_json::Value| answer["result"]["isError"] == true;

    // A bare registration: no flag, nothing in the allowance.
    let bare = replies(&serve(
        &project,
        &[],
        &env,
        &[
            initialize(),
            call(
                1,
                "add_area",
                serde_json::json!({"code": "NAV", "title": "keys", "message": "m"}),
            ),
            call(2, "accept", serde_json::json!({"ids": "SAFE-001", "message": "m"})),
            call(3, "show", serde_json::json!({"key": "vision"})),
        ],
    ));
    let instructions = bare[0]["result"]["instructions"].as_str().unwrap();
    assert!(instructions.contains("Granted here: write, accept"), "{instructions}");
    assert!(!failed(&bare[1]) && !failed(&bare[2]), "{bare:?}");
    assert!(
        failed(&bare[3]) && !bare[3].to_string().contains("Secret words."),
        "{}",
        bare[3]
    );
    assert!(specpnt(&project, &["show", "SAFE-001"]).contains("accepted"));

    // Denied at launch.
    let denied = replies(&serve(
        &project,
        &["--deny-write", "--deny-accept"],
        &env,
        &[
            initialize(),
            call(
                1,
                "add_area",
                serde_json::json!({"code": "KEY", "title": "keys", "message": "m"}),
            ),
            call(2, "accept", serde_json::json!({"ids": "SAFE-002", "message": "m"})),
        ],
    ));
    assert!(failed(&denied[1]) && failed(&denied[2]), "{denied:?}");
    assert!(
        denied[0]["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("Granted here: none"),
        "{denied:?}"
    );

    // Denied by the person for this spec: a launch flag does not lift it.
    let dir = config.join("specpnt");
    fs::create_dir_all(&dir).unwrap();
    let spec = fs::canonicalize(project.join("spec")).unwrap();
    let spec = spec.to_string_lossy().replace('\\', "/");
    let spec = spec.strip_prefix("//?/").unwrap_or(&spec).to_string();
    fs::write(dir.join("allow.ini"), format!("[spec {spec}]\ndeny = accept\n")).unwrap();
    let lifted = replies(&serve(
        &project,
        &["--allow-accept"],
        &env,
        &[
            initialize(),
            call(1, "accept", serde_json::json!({"ids": "SAFE-002", "message": "m"})),
            serde_json::json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        ],
    ));
    assert!(failed(&lifted[1]), "{}", lifted[1]);
    let names: Vec<&str> = lifted[2]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.len() > 30, "{names:?}");
    assert!(
        !names
            .iter()
            .any(|n| n.contains("config") || n.contains("allow") || n.contains("deny")),
        "a tool reaches the allowance: {names:?}"
    );

    // A script running the CLI is held to the person's denial.
    let script = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&project)
        .env_remove("SPECPNT_SPEC")
        .env("SPECPNT_TEST_OS_HOME", &config)
        .args(["accept", "SAFE-003"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!script.status.success(), "{}", String::from_utf8_lossy(&script.stdout));
    assert!(
        String::from_utf8_lossy(&script.stderr).contains("denied"),
        "{}",
        String::from_utf8_lossy(&script.stderr)
    );
    assert!(!specpnt(&project, &["show", "SAFE-003"]).contains("accepted"));
}

/// The operation table, the MCP manifest and the CLI's `--help` agree
/// (convention 1.5, CORE-017): every operation is one CLI command, named
/// `noun verb` for `verb_noun`, whose help names each of its parameters,
/// and every CLI command outside the human-only ones is an operation.
#[test]
fn the_table_the_manifest_and_the_help_agree() {
    let root = Folder::new("agree");
    let tools: serde_json::Value = serde_json::from_str(&specpnt(&root.0, &["tools", "--json"])).unwrap();
    let tools = tools["tools"].as_array().unwrap();
    // Nouns as the CLI spells them; everything else is a word of its own.
    let nouns = [
        ("requirements", "requirement"),
        ("requirement", "requirement"),
        ("areas", "area"),
        ("area", "area"),
        ("decisions", "decision"),
        ("decision", "decision"),
        ("milestones", "milestone"),
        ("milestone", "milestone"),
        ("documents", "document"),
        ("document", "document"),
        ("note", "note"),
        ("project", "project"),
        ("settings", "settings"),
    ];
    let global = ["message", "limit", "cursor"];
    let mut covered = std::collections::BTreeSet::new();
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        let path: Vec<String> = match name.split_once('_') {
            Some((verb, noun)) => {
                let (_, cli) = nouns
                    .iter()
                    .find(|(n, _)| *n == noun)
                    .unwrap_or_else(|| panic!("{name}: no noun"));
                vec![cli.to_string(), verb.to_string()]
            }
            None => vec![name.to_string()],
        };
        covered.insert(path[0].clone());
        let mut args: Vec<&str> = path.iter().map(String::as_str).collect();
        args.push("--help");
        let help = specpnt(&root.0, &args);
        for property in tool["inputSchema"]["properties"].as_object().unwrap().keys() {
            if global.contains(&property.as_str()) {
                continue;
            }
            let flag = format!("--{}", property.replace('_', "-"));
            let positional = format!("<{}>", property.to_uppercase());
            let optional = format!("[{}]", property.to_uppercase());
            assert!(
                help.contains(&flag) || help.contains(&positional) || help.contains(&optional),
                "{name}: `specpnt {}` has neither {flag} nor {positional}\n{help}",
                path.join(" ")
            );
        }
        // The MCP manifest is the table: hints on every tool.
        assert!(tool["annotations"]["readOnlyHint"].is_boolean(), "{name}");
    }
    // The other way: a CLI command is an operation unless it is for the
    // person only (convention 9) or is setup.
    let human = ["init", "install", "tools", "rebuild", "author", "mcp", "config", "help"];
    let help = specpnt(&root.0, &["--help"]);
    let commands: Vec<&str> = help
        .lines()
        .skip_while(|l| !l.starts_with("Commands:"))
        .skip(1)
        .take_while(|l| !l.trim().is_empty())
        .filter_map(|l| l.split_whitespace().next())
        .collect();
    assert!(commands.len() > 20, "{help}");
    for command in commands {
        assert!(
            human.contains(&command) || covered.contains(command),
            "`specpnt {command}` is no operation in the table"
        );
    }
    for global in global {
        assert!(
            help.contains(&format!("--{global}")),
            "--{global} is missing from --help"
        );
    }
}

/// Rebuilding changes stored data directly, so it asks for the project's
/// name on a terminal and cannot run without one (SAFE-005).
#[test]
fn rebuild_needs_the_name_typed_on_a_terminal() {
    let root = Folder::new("rebuild");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let output = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&root.0)
        .env_remove("SPECPNT_SPEC")
        .args(["rebuild"])
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(error.contains("typed on a terminal"), "{error}");
}

/// Counting the person's revisions as agent work is theirs, at a terminal:
/// a script may see the plan, by ID only, but not carry it out, and an
/// agent over MCP has no such operation.
#[test]
fn only_a_terminal_marks_revisions_as_agent_work() {
    let root = Folder::new("author");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let run = |args: &[&str]| {
        confined(env!("CARGO_BIN_EXE_specpnt"))
            .current_dir(&root.0)
            .env_remove("SPECPNT_SPEC")
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let plan = run(&[
        "author",
        "set",
        "--from",
        "cli",
        "--to",
        "cli:script",
        "--plan",
        "--json",
    ]);
    assert!(plan.status.success(), "{}", String::from_utf8_lossy(&plan.stderr));
    let done = run(&["author", "set", "--from", "cli:script", "--to", "cli:script"]);
    assert_eq!(done.status.code(), Some(2), "only cli or cli:terminal");
    let done = run(&["author", "set", "--from", "cli", "--to", "cli:terminal"]);
    assert_eq!(done.status.code(), Some(2), "never to the person");
    let done = run(&["author", "set", "--from", "cli:terminal", "--to", "cli:script"]);
    assert!(!done.status.success());
    let mcp = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&root.0)
        .args(["tools", "--json"])
        .output()
        .unwrap();
    let tools = String::from_utf8_lossy(&mcp.stdout);
    assert!(!tools.contains("author"), "no MCP tool for it");
}

/// The binary run with stdin not a terminal, whatever its exit.
fn run(dir: &Path, args: &[&str]) -> std::process::Output {
    confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(dir)
        .env_remove("SPECPNT_SPEC")
        .args(args)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap()
}

/// `specpnt mcp` with these arguments and environment, sent one JSON-RPC
/// request per line; its output once stdin closes.
fn serve(dir: &Path, args: &[&str], env: &[(&str, &Path)], requests: &[serde_json::Value]) -> std::process::Output {
    let mut command = confined(env!("CARGO_BIN_EXE_specpnt"));
    command
        .current_dir(dir)
        .env_remove("SPECPNT_SPEC")
        .arg("mcp")
        .args(args);
    for (key, value) in env {
        command.env(key, value);
    }
    let mut child = command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = String::new();
    for request in requests {
        input.push_str(&request.to_string());
        input.push('\n');
    }
    use std::io::Write;
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

fn replies(output: &std::process::Output) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn call(id: u64, name: &str, arguments: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                       "params": {"name": name, "arguments": arguments}})
}

/// Allow these powers for the spec in `project`, in the per-user config
/// that SPECPNT_TEST_OS_HOME points at (as `config set` would write it).
fn allow(config: &Path, project: &Path, powers: &str) {
    let dir = config.join("specpnt");
    fs::create_dir_all(&dir).unwrap();
    let spec = fs::canonicalize(project.join("spec")).unwrap();
    let spec = spec.to_string_lossy().replace('\\', "/");
    let spec = spec.strip_prefix("//?/").unwrap_or(&spec).to_string();
    fs::write(dir.join("allow.ini"), format!("[{spec}]\nallow = {powers}\n")).unwrap();
}

/// The keys of an object, sorted.
fn keys(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = value.as_object().unwrap().keys().cloned().collect();
    keys.sort();
    keys
}

/// CORE-002: the CLI and MCP refuse the same invalid change in the same words.
#[test]
fn one_invalid_change_is_refused_alike_by_the_cli_and_mcp() {
    let root = Folder::new("refused");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let cli = run(&root.0, &["req", "add", "NOPE", "One."]);
    assert_eq!(cli.status.code(), Some(1));
    let cli = String::from_utf8_lossy(&cli.stderr);
    let cli = cli.trim().strip_prefix("specpnt: ").unwrap();
    let output = serve(
        &root.0,
        &[],
        &[],
        &[call(
            1,
            "add_requirement",
            serde_json::json!({"area": "NOPE", "statement": "One."}),
        )],
    );
    let reply = &replies(&output)[0]["result"];
    assert_eq!(reply["isError"], true);
    assert_eq!(reply["content"][0]["text"].as_str().unwrap(), cli);
    assert!(cli.contains("NOPE"), "{cli}");
}

/// CORE-004: a requirement is edited, marked built with a note, found by
/// search, and a revision of it reverted, all from the CLI.
#[test]
fn a_requirement_is_edited_built_found_and_reverted_from_the_cli() {
    let root = Folder::new("manage");
    specpnt(&root.0, &["init", "--name", "demo"]);
    specpnt(&root.0, &["area", "add", "CORE", "--title", "the core"]);
    specpnt(&root.0, &["req", "add", "CORE", "First one."]);

    let edited = specpnt(&root.0, &["req", "edit", "CORE-001", "--statement", "First, edited."]);
    assert!(
        edited.contains("CORE-001") && edited.contains("First, edited."),
        "{edited}"
    );
    specpnt(&root.0, &["accept", "CORE-001"]);
    let built = specpnt(&root.0, &["build", "CORE-001", "--note", "tests/proof.rs"]);
    assert!(built.contains("built"), "{built}");
    let shown: serde_json::Value = serde_json::from_str(&specpnt(&root.0, &["show", "CORE-001", "--json"])).unwrap();
    assert_eq!(shown["status"], "built");
    assert_eq!(shown["note"], "tests/proof.rs");
    assert_eq!(shown["statement"], "First, edited.");

    let found = specpnt(&root.0, &["search", "edited"]);
    assert!(found.contains("CORE-001"), "{found}");
    assert!(!specpnt(&root.0, &["search", "nowhere-to-be-found"]).contains("CORE-001"));

    // Undo, newest first: the mark, the acceptance, then the edit.
    let log: serde_json::Value = serde_json::from_str(&specpnt(&root.0, &["log", "CORE-001", "--json"])).unwrap();
    let revision = |message: &str| {
        log["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["message"].as_str().unwrap().starts_with(message))
            .unwrap()["revision"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let show =
        || -> serde_json::Value { serde_json::from_str(&specpnt(&root.0, &["show", "CORE-001", "--json"])).unwrap() };
    specpnt(&root.0, &["revert", &revision("mark built")]);
    assert_eq!(show()["status"], "accepted");
    assert!(show()["note"].is_null());
    specpnt(&root.0, &["revert", &revision("accept")]);
    assert_eq!(show()["status"], "proposed");
    specpnt(&root.0, &["revert", &revision("edit")]);
    assert_eq!(show()["statement"], "First one.");
}

/// CORE-015, MCP-001: `specpnt tools --json` lists exactly what tools/list
/// lists over stdio.
#[test]
fn the_cli_lists_the_same_tools_as_tools_list() {
    let root = Folder::new("tools");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let cli: serde_json::Value = serde_json::from_str(&specpnt(&root.0, &["tools", "--json"])).unwrap();
    let output = serve(
        &root.0,
        &[],
        &[],
        &[serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})],
    );
    let listed = &replies(&output)[0]["result"]["tools"];
    assert!(listed.as_array().unwrap().len() > 30);
    assert_eq!(&cli["tools"], listed);
}

/// CORE-016: bodies come from --body-file, positions from --position, the
/// owner's words are --said/--no-said, and no operation keeps the old verbs.
#[test]
fn the_cli_and_mcp_use_the_shared_verbs_and_flags() {
    let root = Folder::new("verbs");
    for (command, flags) in [
        (&["decision", "add", "--help"][..], &["--body-file"][..]),
        (&["decision", "edit", "--help"], &["--body-file"]),
        (&["milestone", "set", "--help"], &["--body-file", "--position"]),
        (&["document", "set", "--help"], &["--body-file", "--position"]),
        (&["area", "add", "--help"], &["--position"]),
        (&["req", "add", "--help"], &["--said", "--no-said"]),
        (&["req", "edit", "--help"], &["--said", "--no-said"]),
    ] {
        let help = specpnt(&root.0, command);
        for flag in flags {
            assert!(help.contains(flag), "{command:?} has no {flag}\n{help}");
        }
    }
    let tools: serde_json::Value = serde_json::from_str(&specpnt(&root.0, &["tools", "--json"])).unwrap();
    for tool in tools["tools"].as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        assert!(
            !["update_", "get_", "delete_", "write_"]
                .iter()
                .any(|old| name.starts_with(old))
                && name != "history",
            "{name} keeps an old verb"
        );
    }
    for old in ["update", "get", "delete", "write", "history"] {
        assert!(!run(&root.0, &[old, "--help"]).status.success(), "`specpnt {old}`");
    }
}

/// CORE-018: under --json a write prints one JSON value and nothing else;
/// a failure exits 1 with one `specpnt: ` line on stderr.
#[test]
fn json_output_is_one_value_and_a_failure_one_line() {
    let root = Folder::new("json");
    specpnt(&root.0, &["init", "--name", "demo"]);
    specpnt(&root.0, &["area", "add", "CORE", "--title", "the core"]);
    let added = run(&root.0, &["req", "add", "CORE", "One.", "--json"]);
    assert!(added.status.success());
    let stdout = String::from_utf8_lossy(&added.stdout);
    assert_eq!(stdout.trim().lines().count(), 1, "{stdout}");
    let value: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["result"]["id"], "CORE-001");
    // The text form's notes about files written are not on stdout here.
    assert!(!stdout.contains("wrote "), "{stdout}");

    let failed = run(&root.0, &["show", "NOPE-001"]);
    assert_eq!(failed.status.code(), Some(1));
    assert!(failed.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert_eq!(stderr.trim_end().lines().count(), 1, "{stderr}");
    assert!(stderr.starts_with("specpnt: "), "{stderr}");
}

/// CORE-019: `specpnt log` shows revision times as YYYY-MM-DD HH:MM:SS.
#[test]
fn the_log_shows_times_to_the_second() {
    let root = Folder::new("times");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let log = specpnt(&root.0, &["log"]);
    let first = log.lines().next().unwrap();
    let stamp: Vec<char> = first.chars().take(19).collect();
    for (i, c) in stamp.iter().enumerate() {
        let ok = match i {
            4 | 7 => *c == '-',
            10 => *c == ' ',
            13 | 16 => *c == ':',
            _ => c.is_ascii_digit(),
        };
        assert!(ok, "{first}");
    }
    assert_eq!(first.chars().nth(19), Some(' '), "{first}");
}

/// MCP-004: an allowance alone grants nothing, and --allow-write without
/// its allowance keeps the server from starting.
#[test]
fn an_allowance_without_the_launch_flag_grants_nothing() {
    let root = Folder::new("allowance");
    let project = root.0.join("project");
    fs::create_dir_all(&project).unwrap();
    let config = root.0.join("config");
    specpnt(&project, &["init", "--name", "demo"]);
    allow(&config, &project, "content");
    let env = [("SPECPNT_TEST_OS_HOME", config.as_path())];
    let show = [call(1, "show", serde_json::json!({"key": "README"}))];

    let unflagged = serve(&project, &[], &env, &show);
    assert!(unflagged.status.success());
    let reply = &replies(&unflagged)[0]["result"];
    assert_eq!(reply["isError"], true);
    assert!(
        reply["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("--allow-content"),
        "{reply}"
    );

    // A power the person denied for this spec is withheld, not a refusal
    // to start (A19, A20): `--allow-write` does not lift it, the
    // instructions say so, and a write is refused.
    let dir = config.join("specpnt");
    let spec = fs::read_to_string(dir.join("allow.ini")).unwrap();
    fs::write(dir.join("allow.ini"), format!("{spec}deny = write\n")).unwrap();
    let initialize = serde_json::json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
                                        "params": {"protocolVersion": "2025-11-25"}});
    let area = call(2, "add_area", serde_json::json!({"code": "X", "title": "t"}));
    let write = serve(&project, &["--allow-write"], &env, &[initialize, area]);
    assert!(write.status.success(), "{}", String::from_utf8_lossy(&write.stderr));
    let answers = replies(&write);
    let instructions = answers[0]["result"]["instructions"].as_str().unwrap();
    assert!(
        instructions.contains("write denied by the person for this spec"),
        "{instructions}"
    );
    assert_eq!(answers[1]["result"]["isError"], true, "{}", answers[1]);
}

/// MCP-009: on a git-backed spec an add over the CLI's --json and over MCP
/// report the same keys, with the files written and the commit.
#[test]
fn an_add_reports_the_same_keys_on_both_faces() {
    let root = Folder::new("schema");
    let project = root.0.join("project");
    let spec = project.join("spec");
    fs::create_dir_all(&spec).unwrap();
    git(&spec, &["init", "-q", "-b", "main"]);
    identity(&spec);
    specpnt(&project, &["init", "--name", "demo"]);
    specpnt(&project, &["area", "add", "CORE", "--title", "the core"]);
    let config = root.0.join("config");
    allow(&config, &project, "content");

    let cli: serde_json::Value =
        serde_json::from_str(&specpnt(&project, &["req", "add", "CORE", "One.", "--json"])).unwrap();
    let output = serve(
        &project,
        &["--allow-content"],
        &[("SPECPNT_TEST_OS_HOME", config.as_path())],
        &[call(
            1,
            "add_requirement",
            serde_json::json!({"area": "CORE", "statement": "Two."}),
        )],
    );
    let reply = &replies(&output)[0]["result"];
    assert_eq!(reply["isError"], false, "{reply}");
    let mcp: serde_json::Value = serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();

    assert_eq!(keys(&cli), keys(&mcp));
    assert_eq!(keys(&cli["result"]), keys(&mcp["result"]));
    assert_eq!(keys(&cli["changed"]), keys(&mcp["changed"]));
    for value in [&cli, &mcp] {
        let changed = &value["changed"];
        assert!(!changed["files"]["written"].as_array().unwrap().is_empty(), "{value}");
        assert!(!changed["commit"].as_str().unwrap().is_empty(), "{value}");
    }
}

/// SAFE-005: rebuild is no operation on the table, so never on MCP.
#[test]
fn rebuild_is_no_tool() {
    let root = Folder::new("norebuild");
    let tools: serde_json::Value = serde_json::from_str(&specpnt(&root.0, &["tools", "--json"])).unwrap();
    for tool in tools["tools"].as_array().unwrap() {
        assert!(!tool["name"].as_str().unwrap().contains("rebuild"), "{tool}");
    }
}

/// SAFE-007: a CLI write whose stdin is no terminal is recorded as cli:script.
#[test]
fn a_write_from_a_script_is_recorded_as_a_script() {
    let root = Folder::new("script");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let added = run(&root.0, &["area", "add", "CORE", "--title", "the core"]);
    assert!(added.status.success());
    let log = specpnt(&root.0, &["log", "CORE"]);
    assert!(log.contains("cli:script"), "{log}");
    assert!(!log.contains("cli:terminal"), "{log}");
}

/// SAFE-009: marking revisions as agent work from a script is refused,
/// saying it needs a terminal, and nothing is recorded.
#[test]
fn marking_revisions_from_a_script_is_refused_saying_why() {
    let root = Folder::new("authorscript");
    specpnt(&root.0, &["init", "--name", "demo"]);
    let before = specpnt(&root.0, &["log"]);
    let done = run(&root.0, &["author", "set", "--from", "cli", "--to", "cli:script"]);
    assert_eq!(done.status.code(), Some(1));
    let error = String::from_utf8_lossy(&done.stderr);
    assert!(error.contains("typed on a terminal"), "{error}");
    assert_eq!(specpnt(&root.0, &["log"]), before);
}

/// Run specpnt with a commit identity in the environment, since a fresh
/// spec repository has none of its own.
fn specpnt_committing(dir: &Path, args: &[&str], path: Option<&std::ffi::OsStr>) -> String {
    let mut command = confined(env!("CARGO_BIN_EXE_specpnt"));
    command
        .current_dir(dir)
        .env_remove("SPECPNT_SPEC")
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .args(args)
        .stdin(std::process::Stdio::null());
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "specpnt {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).to_string()
}

/// GIT-001: `init --git` in a project makes spec/ its own git repository
/// with a commit, ignored by the project's repository.
#[test]
fn init_makes_the_spec_a_git_repository_the_project_ignores() {
    let root = Folder::new("initgit");
    git(&root.0, &["init", "-q"]);
    specpnt_committing(&root.0, &["init", "--name", "demo", "--git"], None);
    let spec = root.0.join("spec");
    assert!(spec.join(".git").exists());
    assert!(!git(&spec, &["log", "--format=%H"]).trim().is_empty());
    let ignore = fs::read_to_string(root.0.join(".gitignore")).unwrap();
    assert!(ignore.lines().any(|l| l.trim() == "/spec/"), "{ignore}");
    assert!(!git(&root.0, &["status", "--porcelain"]).contains("spec/"));
}

/// GIT-001 and CORE-018: a plain init makes no git repository unasked and
/// says in one line how to add one; under --json that line is a note on
/// stderr, and stdout holds the result alone.
#[test]
fn a_plain_init_makes_no_git_and_says_how_to_add_it() {
    let root = Folder::new("initplain");
    let said = specpnt(&root.0, &["init", "--name", "demo"]);
    assert!(!root.0.join("spec/.git").exists());
    let last = said.lines().last().unwrap_or_default();
    assert!(
        last.contains("specpnt init --git") && last.contains("specpnt install git"),
        "{said}"
    );

    let other = Folder::new("initplainjson");
    let output = confined(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&other.0)
        .env_remove("SPECPNT_SPEC")
        .args(["init", "--name", "demo", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.lines().count(), 1, "{stdout}");
    serde_json::from_str::<serde_json::Value>(stdout.trim()).unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(stderr.trim().lines().count(), 1, "{stderr}");
    assert!(stderr.contains("specpnt install git"), "{stderr}");
}

/// GIT-001: `install git` adds git to a spec made without it.
#[test]
fn install_git_makes_an_existing_spec_a_git_repository() {
    let root = Folder::new("installgit");
    git(&root.0, &["init", "-q"]);
    specpnt(&root.0, &["init", "--name", "demo"]);
    let spec = root.0.join("spec");
    assert!(!spec.join(".git").exists());
    specpnt_committing(&root.0, &["install", "git"], None);
    assert!(spec.join(".git").exists());
    assert!(!git(&spec, &["log", "--format=%H"]).trim().is_empty());
    let ignore = fs::read_to_string(root.0.join(".gitignore")).unwrap();
    assert!(ignore.lines().any(|l| l.trim() == "/spec/"), "{ignore}");
}

/// GIT-001: `init --create-remote` asks gh for a private repository and
/// uses it as the spec's remote. A stand-in gh, built here so it runs as a
/// program on every OS, records what it was asked.
#[test]
fn init_asks_gh_for_a_private_remote() {
    let root = Folder::new("gh");
    let bin = root.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let source = bin.join("gh.rs");
    fs::write(
        &source,
        r#"fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let log = std::env::current_exe().unwrap().with_file_name("gh-args.txt");
    std::fs::write(log, args.join("\n")).unwrap();
    println!("https://github.com/owner/demo-spec");
}
"#,
    )
    .unwrap();
    build(&source, &bin.join(format!("gh{}", std::env::consts::EXE_SUFFIX)));
    // The stand-in gh and the sandbox's git, and nothing else: were the
    // stand-in missing, no real gh could be found in its place.
    let path = std::env::join_paths([bin.clone(), sandbox().bin.clone()]).unwrap();

    let project = root.0.join("project");
    fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "-q"]);
    specpnt_committing(
        &project,
        &["init", "--name", "demo", "--create-remote", "owner/demo-spec"],
        Some(&path),
    );
    let asked = fs::read_to_string(bin.join("gh-args.txt")).unwrap();
    let asked: Vec<&str> = asked.lines().collect();
    assert_eq!(&asked[..3], ["repo", "create", "owner/demo-spec"], "{asked:?}");
    assert!(asked.contains(&"--private"), "{asked:?}");
    assert!(!asked.contains(&"--public"), "{asked:?}");
    let remote = git(&project.join("spec"), &["remote", "get-url", "origin"]);
    assert_eq!(remote.trim(), "https://github.com/owner/demo-spec.git");
}

/// A stand-in `claude` for `install --run`: it logs each call to
/// `claude-calls.log` in its home and keeps one registration the way
/// Claude Code does, in `~/.claude.json` for user scope and `.mcp.json` in
/// the folder for project scope. Nothing reaches a real Claude Code.
const STAND_IN_CLAUDE: &str = r#"
use std::io::Write;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
    let home = std::path::Path::new(&home);
    let mut log = std::fs::OpenOptions::new().create(true).append(true)
        .open(home.join("claude-calls.log")).unwrap();
    writeln!(log, "{}", args.join(" ")).unwrap();
    let file = |scope: &str| if scope == "user" { home.join(".claude.json") }
        else { std::env::current_dir().unwrap().join(".mcp.json") };
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["mcp", "add", "--scope", scope, name, "--", command, rest @ ..] => {
            let rest: Vec<String> = rest.iter().map(|a| format!("{a:?}")).collect();
            let entry = format!("{{\"mcpServers\":{{{name:?}:{{\"type\":\"stdio\",\"command\":{command:?},\"args\":[{}],\"env\":{{}}}}}}}}", rest.join(","));
            std::fs::write(file(scope), entry).unwrap();
        }
        ["mcp", "remove", "--scope", scope, _] => std::fs::write(file(scope), "{\"mcpServers\":{}}").unwrap(),
        other => { eprintln!("stand-in claude: unexpected {other:?}"); std::process::exit(2) }
    }
}
"#;

/// A21, MCP-018: the bare install command registers exactly its line;
/// `--print` shows it and changes nothing; an identical registration is
/// left alone, a different one refused unless `--replace`, and a
/// per-project entry that wins here is named and left alone. Plain output
/// is paste-ready lines and `#` lines; JSON has the family's fields.
#[test]
fn one_install_command_registers_or_prints() {
    let root = Folder::new("install-run");
    let (bin, home, work, other) = (
        root.0.join("bin"),
        root.0.join("home"),
        root.0.join("work"),
        root.0.join("other"),
    );
    for dir in [&bin, &home, &work, &other] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(root.0.join("claude.rs"), STAND_IN_CLAUDE).unwrap();
    build(
        &root.0.join("claude.rs"),
        &bin.join(format!("claude{}", std::env::consts::EXE_SUFFIX)),
    );
    let path = std::env::join_paths([bin.clone(), sandbox().bin.clone()]).unwrap();
    let run = |dir: &Path, with_claude: bool, args: &[&str]| {
        let mut command = confined(env!("CARGO_BIN_EXE_specpnt"));
        if with_claude {
            command.env("PATH", &path);
        }
        command
            .env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("SPECPNT_TEST_OS_HOME", &home)
            .current_dir(dir)
            .args(args)
            .output()
            .unwrap()
    };
    let out = |o: &std::process::Output| String::from_utf8_lossy(&o.stdout).to_string();
    let err = |o: &std::process::Output| String::from_utf8_lossy(&o.stderr).to_string();
    let json = |o: &std::process::Output| -> serde_json::Value { serde_json::from_slice(&o.stdout).unwrap() };
    let calls = || fs::read_to_string(home.join("claude-calls.log")).unwrap_or_default();
    // Every plain line is a comment or a line to paste, naming the tool bare.
    let plain = |text: &str| {
        for line in text.lines() {
            assert!(
                line.starts_with('#') || line.starts_with("claude mcp ") || line.starts_with("specpnt config "),
                "not a comment or a line to paste: {line:?}\n{text}"
            );
        }
    };
    let line = "claude mcp add --scope user specpnt -- specpnt mcp --allow-content";

    // --print shows and changes nothing.
    let printed = run(&work, true, &["install", "mcp-claude-code", "--print"]);
    assert!(printed.status.success(), "{}", err(&printed));
    plain(&out(&printed));
    assert!(
        out(&printed)
            .lines()
            .any(|l| l == "claude mcp add --scope user specpnt -- specpnt mcp"),
        "{}",
        out(&printed)
    );
    let printed = run(
        &work,
        true,
        &[
            "install",
            "mcp-claude-code",
            "--print",
            "--allow-content",
            "--deny-push",
        ],
    );
    plain(&out(&printed));
    assert!(
        out(&printed).lines().any(|l| l == format!("{line} --deny-push")),
        "{}",
        out(&printed)
    );
    assert!(
        out(&printed)
            .lines()
            .any(|l| l == "specpnt config set spec --allow content"),
        "{}",
        out(&printed)
    );
    let value = json(&run(
        &work,
        true,
        &["--json", "install", "mcp-claude-code", "--print", "--allow-content"],
    ));
    assert_eq!(value["target"], "mcp-claude-code");
    assert_eq!(value["scope"], "user");
    assert_eq!(value["line"], line);
    assert_eq!(
        value["command"],
        serde_json::json!([
            "claude",
            "mcp",
            "add",
            "--scope",
            "user",
            "specpnt",
            "--",
            "specpnt",
            "mcp",
            "--allow-content"
        ])
    );
    assert_eq!(value["allowance"], "specpnt config set spec --allow content");
    assert_eq!(value["status"], "printed");
    assert!(value["existing"].is_null() && value["said"].is_null(), "{value}");
    assert_eq!(calls(), "");

    // No claude: one sentence, the line printed, non-zero.
    let missing = run(&work, false, &["install", "mcp-claude-code", "--allow-content"]);
    assert!(!missing.status.success());
    assert!(out(&missing).lines().any(|l| l == line), "{}", out(&missing));
    assert!(
        err(&missing).contains("claude") && err(&missing).trim().lines().count() == 1,
        "{}",
        err(&missing)
    );

    // The bare command performs exactly the line, and nothing else.
    let ran = run(&work, true, &["install", "mcp-claude-code", "--allow-content"]);
    assert!(ran.status.success(), "{}", err(&ran));
    assert_eq!(calls(), format!("{}\n", &line["claude ".len()..]));
    plain(&out(&ran));
    assert!(
        out(&ran).contains("user scope") && out(&ran).lines().any(|l| l == line),
        "{}",
        out(&ran)
    );
    assert!(
        out(&ran)
            .lines()
            .any(|l| l == "specpnt config set spec --allow content"),
        "{}",
        out(&ran)
    );
    assert!(
        !home.join("specpnt").join("allow.ini").exists(),
        "install sets no allowance"
    );

    // Identical: said, unchanged, exit 0.
    let again = run(
        &work,
        true,
        &["--json", "install", "mcp-claude-code", "--allow-content"],
    );
    assert!(again.status.success(), "{}", err(&again));
    assert_eq!(json(&again)["status"], "unchanged");
    assert!(json(&again)["said"].as_str().unwrap().contains("already registered"));
    assert_eq!(calls().lines().count(), 1);

    // Different: both shown, refused, unchanged; with --print, noted and exit 0.
    let differs = run(&work, true, &["--json", "install", "mcp-claude-code"]);
    assert!(!differs.status.success());
    let value = json(&differs);
    assert_eq!(value["status"], "refused");
    assert_eq!(value["existing"], "specpnt mcp --allow-content");
    assert!(value["said"].as_str().unwrap().contains("--replace"), "{value}");
    let looked = run(&work, true, &["install", "mcp-claude-code", "--print"]);
    assert!(looked.status.success(), "{}", err(&looked));
    plain(&out(&looked));
    assert!(out(&looked).contains("specpnt mcp --allow-content"), "{}", out(&looked));
    assert_eq!(calls().lines().count(), 1);

    // --replace removes and adds at that scope only.
    let replaced = run(&work, true, &["install", "mcp-claude-code", "--replace"]);
    assert!(replaced.status.success(), "{}", err(&replaced));
    assert_eq!(
        calls(),
        "mcp add --scope user specpnt -- specpnt mcp --allow-content\n\
         mcp remove --scope user specpnt\n\
         mcp add --scope user specpnt -- specpnt mcp\n"
    );

    // A per-project entry that would win here is named and left alone.
    let entry = r#"{"mcpServers":{"specpnt":{"command":"specpnt","args":["mcp","--deny-accept"]}}}"#;
    fs::write(work.join(".mcp.json"), entry).unwrap();
    let shadowed = run(&work, true, &["install", "mcp-claude-code"]);
    assert!(shadowed.status.success(), "{}", err(&shadowed));
    plain(&out(&shadowed));
    assert!(out(&shadowed).contains(".mcp.json"), "{}", out(&shadowed));
    assert_eq!(fs::read_to_string(work.join(".mcp.json")).unwrap(), entry);
    assert_eq!(calls().lines().count(), 3);

    // --scope project registers in the folder it runs in.
    let project = run(&other, true, &["install", "mcp-claude-code", "--scope", "project"]);
    assert!(project.status.success(), "{}", err(&project));
    assert!(
        calls().ends_with("mcp add --scope project specpnt -- specpnt mcp\n"),
        "{}",
        calls()
    );
    assert!(other.join(".mcp.json").is_file());

    // --run is gone: refused like any unknown flag, on both targets, and
    // nothing ran.
    let before = calls();
    for target in ["mcp-claude-code", "mcp-opencode"] {
        let refused = run(&work, true, &["install", target, "--run"]);
        assert!(!refused.status.success(), "{target}: {}", out(&refused));
        assert!(
            err(&refused).contains("unexpected argument '--run'"),
            "{}",
            err(&refused)
        );
    }
    assert_eq!(calls(), before);
    let help = run(&work, false, &["install", "--help"]);
    assert!(
        !out(&help).contains("--run") && out(&help).contains("--print"),
        "{}",
        out(&help)
    );
}
