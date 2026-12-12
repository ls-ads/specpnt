//! The binary against real git: a spec is made, changed, committed, cloned
//! elsewhere and rebuilt from what was committed.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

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
    let output = Command::new(env!("CARGO_BIN_EXE_specpnt"))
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
    let output = Command::new("git").current_dir(dir).args(args).output().unwrap();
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
    specpnt(&project, &["render", "--take-over"]);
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
    let mut child = Command::new(env!("CARGO_BIN_EXE_specpnt"))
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
    let mut child = Command::new(env!("CARGO_BIN_EXE_specpnt"))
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
        let mut child = Command::new(env!("CARGO_BIN_EXE_specpnt"))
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
                    r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"show","arguments":{"key":"README"}}}"#,
                    "\n"
                )
                .as_bytes(),
            )
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let refused = start(&["mcp", "--allow-content"]);
    assert!(!refused.status.success());
    let error = String::from_utf8_lossy(&refused.stderr);
    assert!(
        error.contains("--allow-content") && error.contains("specpnt config set") && error.contains("allow.ini"),
        "{error}"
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
    assert!(!start(&["mcp", "--allow-content"]).status.success());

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
    let human = [
        "view", "init", "install", "tools", "rebuild", "author", "mcp", "config", "help",
    ];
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
    let output = Command::new(env!("CARGO_BIN_EXE_specpnt"))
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
        Command::new(env!("CARGO_BIN_EXE_specpnt"))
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
    let mcp = Command::new(env!("CARGO_BIN_EXE_specpnt"))
        .current_dir(&root.0)
        .args(["tools", "--json"])
        .output()
        .unwrap();
    let tools = String::from_utf8_lossy(&mcp.stdout);
    assert!(!tools.contains("author"), "no MCP tool for it");
}
