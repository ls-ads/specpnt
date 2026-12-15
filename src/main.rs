use std::{
    fs,
    io::{self, IsTerminal, Read},
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde_json::{Map, Value, json};

use specpnt::{
    allow, git,
    home::Home,
    install, mcp, model,
    render::{self, path_of},
    spec::{self, InitOptions, Spec},
    tools, tui,
};

#[derive(Parser)]
#[command(
    name = "specpnt",
    bin_name = "specpnt",
    // `specpnt 0.1.0-alpha (SHORTSHA YYYY-MM-DD)`: build.rs names the commit.
    version = concat!(env!("CARGO_PKG_VERSION"), " (", env!("SPECPNT_BUILD"), ")"),
    about = "Specifications as data: requirements, decisions, milestones and documents, versioned in SQLite and \
             committed to the spec's private git repository.",
    after_help = "With no command, opens the viewer. The spec is found from the current folder: `spec/` here or \
                  in a folder above, or the folder itself when inside it."
)]
struct Args {
    /// The spec folder (default: found from the current folder; or SPECPNT_SPEC).
    #[arg(long, global = true)]
    spec: Option<PathBuf>,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// Why: recorded with each revision and used as the commit message.
    #[arg(long, short, global = true)]
    message: Option<String>,
    /// Page size for lists (1 to 1000; 100 when left out).
    #[arg(long, global = true)]
    limit: Option<i64>,
    /// Where the next page starts, from the last page's next_cursor.
    #[arg(long, global = true)]
    cursor: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Open the viewer (the default).
    View,
    /// Create a spec in a project (or take over its existing spec/ folder and git repository).
    Init {
        /// The project folder (default: the current one).
        #[arg(default_value = ".")]
        project: PathBuf,
        /// The project's name (default: the folder's name).
        #[arg(long)]
        name: Option<String>,
        /// Who accepts requirements, as the spec should name them.
        #[arg(long)]
        owner: Option<String>,
        /// The spec folder's name inside the project.
        #[arg(long, default_value = "spec")]
        folder: String,
        /// Make the spec folder its own git repository, ignored by the project's.
        #[arg(long)]
        git: bool,
        /// The spec repository's remote URL (kept if one is set already).
        #[arg(long)]
        remote: Option<String>,
        /// Create a private GitHub repository OWNER/NAME with gh and use it as the remote.
        #[arg(long, value_name = "OWNER/NAME")]
        create_remote: Option<String>,
    },
    /// Register the MCP server with an agent harness, or add git to an existing spec.
    ///
    /// `specpnt install mcp-claude-code --run` registers the server once per
    /// machine. Without `--run` it prints the `claude mcp add` line and
    /// changes nothing. Write, accept and push are on by default; with
    /// `--allow-content` it also prints the line you run in each project
    /// whose spec's text agents may read.
    Install {
        /// mcp-claude-code, mcp-opencode, claude-md or git.
        target: String,
        /// `user` registers the server once, for every project (the
        /// default); `project` registers it in this folder only.
        #[arg(long, value_parser = ["user", "project"], default_value = "user")]
        scope: String,
        /// Launch flag: let the agent receive the spec's text, where the spec also allows it.
        #[arg(long)]
        allow_content: bool,
        /// Launch flag: turn off changing or removing what exists.
        #[arg(long)]
        deny_write: bool,
        /// Launch flag: turn off accepting and marking what the owner said.
        #[arg(long)]
        deny_accept: bool,
        /// Launch flag: turn off pushing the spec repository.
        #[arg(long)]
        deny_push: bool,
        /// Run the printed `claude mcp add` line instead of printing it.
        #[arg(long)]
        run: bool,
        /// With --run: replace a different specpnt registration at that scope.
        #[arg(long, requires = "run")]
        replace: bool,
        /// For `git`: the remote to add.
        #[arg(long)]
        remote: Option<String>,
        /// For `git`: create a private GitHub repository OWNER/NAME with gh.
        #[arg(long, value_name = "OWNER/NAME")]
        create_remote: Option<String>,
    },
    /// The spec at a glance: read order, counts, open decisions, conventions.
    Overview,
    /// Where the spec is, its git state, and whether its files match the database.
    Status,
    /// Requirements.
    #[command(subcommand, visible_alias = "req")]
    Requirement(RequirementCommand),
    /// Show any item: a requirement, decision, milestone, area or document.
    Show { key: String },
    /// Accept requirements or decisions (the owner's call).
    Accept {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Mark requirements built, citing what proves it.
    Build {
        #[arg(required = true)]
        ids: Vec<String>,
        /// The test or record that proves it.
        #[arg(long, required = true)]
        note: String,
    },
    /// Put requirements or decisions back to proposed.
    Propose {
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// Drop requirements, with a reason. They stay, and their IDs are never reused.
    Drop {
        #[arg(required = true)]
        ids: Vec<String>,
        #[arg(long, required = true)]
        reason: String,
    },
    /// Mark an open question answered by the decision that answered it.
    Answer {
        /// The question, such as Q-003.
        id: String,
        /// The decision that answered it, such as D-007.
        #[arg(long, required = true)]
        by: String,
    },
    /// Requirement areas.
    #[command(subcommand)]
    Area(AreaCommand),
    /// Decisions and open questions.
    #[command(subcommand, visible_alias = "dec")]
    Decision(DecisionCommand),
    /// Milestones.
    #[command(subcommand, visible_alias = "ms")]
    Milestone(MilestoneCommand),
    /// Dated notes on decisions.
    #[command(subcommand)]
    Note(NoteCommand),
    /// Documents: vision, architecture, built records ...
    #[command(subcommand, visible_alias = "doc")]
    Document(DocumentCommand),
    /// The project's name and owner.
    #[command(subcommand)]
    Project(ProjectCommand),
    /// Revisions, newest first, of everything or of one item.
    Log {
        key: Option<String>,
        /// requirement, decision, milestone, document, area or project.
        #[arg(long)]
        kind: Option<String>,
    },
    /// Put an item back as it was before a revision.
    Revert { revision: String },
    /// Find text anywhere in the spec.
    Search { query: String },
    /// What is inconsistent in the spec. Exits 1 when there are errors.
    Check,
    /// Run a JSON list of operations as one change: [{"op": "add_requirement", ...}, ...]. `-` reads stdin.
    Apply {
        /// A JSON file of the operations; `-` reads stdin.
        operations: PathBuf,
    },
    /// The operations `apply` and the MCP server take, with their arguments.
    Tools,
    /// The whole spec as JSON.
    Export,
    /// Write the Markdown files from the database.
    Render {
        /// Replace files that exist but were not written by specpnt.
        #[arg(long)]
        take_over: bool,
        /// Also replace files edited by hand since specpnt wrote them.
        #[arg(long)]
        force: bool,
    },
    /// Commit the spec's files now (and push with --push).
    Sync {
        #[arg(long)]
        push: bool,
    },
    /// Who the spec's revisions are counted as, for the guard on the person's work.
    #[command(subcommand)]
    Author(AuthorCommand),
    /// Rebuild the database from the journal, dropping what only the database had.
    Rebuild {
        /// Instead, write revisions only the database has back into the journal.
        #[arg(long)]
        to_journal: bool,
    },
    /// This spec's own settings, which travel with it.
    #[command(subcommand)]
    Settings(SettingsCommand),
    /// Serve MCP on stdio for an agent harness.
    Mcp {
        /// Let the agent receive the spec's text (also allowed per user: `specpnt config set`).
        #[arg(long)]
        allow_content: bool,
        /// Write is on by default (convention A20): accepted, and changes nothing.
        #[arg(long)]
        allow_write: bool,
        /// Accept is on by default (convention A20): accepted, and changes nothing.
        #[arg(long)]
        allow_accept: bool,
        /// Push is on by default (convention A20): accepted, and changes nothing.
        #[arg(long)]
        allow_push: bool,
        /// Turn off changing or removing what exists, reverting and applying.
        #[arg(long)]
        deny_write: bool,
        /// Turn off accepting requirements and decisions and marking what the owner said.
        #[arg(long)]
        deny_accept: bool,
        /// Turn off pushing the spec repository.
        #[arg(long)]
        deny_push: bool,
    },
    /// Per-user setup outside any project: which specs let an agent's powers take effect.
    #[command(subcommand)]
    Config(ConfigCommand),
}

#[derive(Subcommand)]
enum ConfigCommand {
    /// The folder specpnt's per-user files are in.
    Path,
    /// Every spec that allows agent powers.
    List,
    /// What one spec allows (default: the spec here).
    Show { spec: Option<PathBuf> },
    /// Allow content for agents on a spec, or deny a power that is on by default (write, accept, push).
    /// Asks you to type the project's name.
    #[command(group = clap::ArgGroup::new("change").required(true).multiple(true).args(["allow", "deny"]))]
    Set {
        spec: Option<PathBuf>,
        /// The whole allowance: content (write, accept and push are on by default); `none` for nothing.
        #[arg(long, value_delimiter = ',', value_parser = ["content", "write", "accept", "push", "none"])]
        allow: Option<Vec<String>>,
        /// The whole list of powers turned off for agents on this spec; `none` to turn none off.
        #[arg(long, value_delimiter = ',', value_parser = ["write", "accept", "push", "none"])]
        deny: Option<Vec<String>>,
    },
    /// Stop allowing agent powers on a spec.
    Remove {
        spec: Option<PathBuf>,
        /// Do not ask.
        #[arg(long)]
        yes: bool,
    },
    /// Say whether every listed spec still exists.
    Check,
}

#[derive(Subcommand)]
enum RequirementCommand {
    /// List requirements.
    List {
        #[arg(long)]
        area: Option<String>,
        #[arg(long)]
        status: Option<String>,
        /// Only work still to do: proposed, or accepted and not standing.
        #[arg(long)]
        open: bool,
        #[arg(long)]
        milestone: Option<String>,
        #[arg(long)]
        priority: Option<String>,
        /// Only the owner's own words.
        #[arg(long)]
        said: bool,
        #[arg(long, short)]
        query: Option<String>,
    },
    /// Add a requirement: one testable sentence. Prints its new ID.
    Add {
        area: String,
        statement: String,
        #[arg(long)]
        why: Option<String>,
        #[arg(long)]
        priority: Option<String>,
        #[arg(long)]
        milestone: Option<String>,
        #[arg(long)]
        status: Option<String>,
        /// The owner said this in their own words.
        #[arg(long, conflicts_with = "no_said")]
        said: bool,
        /// Not the owner's own words (the default).
        #[arg(long)]
        no_said: bool,
        #[arg(long)]
        note: Option<String>,
        #[arg(long)]
        reason: Option<String>,
        /// Part of the requirement beyond its one line, such as criteria.
        #[arg(long)]
        detail: Option<String>,
        /// The owner's own words, apart from the statement.
        #[arg(long)]
        words: Option<String>,
        /// The owner's words are a paraphrase.
        #[arg(long)]
        paraphrased: bool,
        /// A place outside the milestones: "always", "per target", a phase.
        #[arg(long, conflicts_with = "milestone")]
        placement: Option<String>,
        /// The day it was first written down (YYYY-MM-DD).
        #[arg(long)]
        created: Option<String>,
        /// The day it was dropped, for --status dropped (YYYY-MM-DD).
        #[arg(long)]
        dropped: Option<String>,
        /// Keep this ID instead of taking the next one.
        #[arg(long)]
        id: Option<String>,
    },
    /// Change a requirement.
    Edit {
        id: String,
        #[arg(long)]
        statement: Option<String>,
        #[arg(long)]
        why: Option<String>,
        #[arg(long)]
        priority: Option<String>,
        #[arg(long)]
        milestone: Option<String>,
        #[arg(long)]
        note: Option<String>,
        /// The owner said this in their own words (owner only).
        #[arg(long, conflicts_with = "no_said")]
        said: bool,
        /// Not the owner's own words.
        #[arg(long)]
        no_said: bool,
        #[arg(long)]
        detail: Option<String>,
        /// The owner's own words (owner only); "" removes them.
        #[arg(long)]
        words: Option<String>,
        /// The owner's words are a paraphrase.
        #[arg(long, conflicts_with = "verbatim")]
        paraphrased: bool,
        /// The owner's words are verbatim.
        #[arg(long)]
        verbatim: bool,
        /// A place outside the milestones; "" takes it out.
        #[arg(long)]
        placement: Option<String>,
        /// Refuse if someone changed it since this version.
        #[arg(long)]
        expect_version: Option<i64>,
    },
}

#[derive(Subcommand)]
enum AreaCommand {
    List,
    Add {
        code: String,
        #[arg(long)]
        title: String,
        #[arg(long)]
        about: Option<String>,
        #[arg(long)]
        position: Option<i64>,
    },
    Edit {
        code: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        about: Option<String>,
        #[arg(long)]
        position: Option<i64>,
    },
}

#[derive(Subcommand)]
enum DecisionCommand {
    List {
        #[arg(long)]
        status: Option<String>,
        #[arg(long, short)]
        query: Option<String>,
    },
    /// Record a decision (proposed) or, with --question, an open question.
    Add {
        title: String,
        #[arg(long)]
        body: Option<String>,
        /// Read the body from a file (`-` for stdin).
        #[arg(long)]
        body_file: Option<PathBuf>,
        #[arg(long)]
        question: bool,
        #[arg(long)]
        status: Option<String>,
        #[arg(long, num_args = 1..)]
        supersedes: Vec<String>,
        /// KIND:ID, such as amends:D-003 (amends, extends, resolves,
        /// satisfies, partly-supersedes). Repeat for more.
        #[arg(long = "links", alias = "link")]
        links: Vec<String>,
        #[arg(long)]
        date: Option<String>,
        #[arg(long)]
        id: Option<String>,
    },
    /// Edit an open or proposed decision.
    Edit {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        body_file: Option<PathBuf>,
        /// open or proposed. Accepting is `specpnt accept`.
        #[arg(long, value_parser = ["open", "proposed"])]
        status: Option<String>,
        /// Replace its links: KIND:ID, repeated.
        #[arg(long = "links", alias = "link")]
        links: Vec<String>,
        /// Remove all its links.
        #[arg(long, conflicts_with = "links")]
        no_links: bool,
        /// Refuse if someone changed it since this version.
        #[arg(long)]
        expect_version: Option<i64>,
        /// Edit an accepted decision anyway (for a typo).
        #[arg(long)]
        force: bool,
    },
}

#[derive(Subcommand)]
enum NoteCommand {
    /// Add a dated note to a decision, accepted ones included.
    Add {
        id: String,
        text: String,
        #[arg(long)]
        date: Option<String>,
    },
}

#[derive(Subcommand)]
enum ProjectCommand {
    /// Set the project's name or owner.
    Set {
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        owner: Option<String>,
    },
}

#[derive(Subcommand)]
enum MilestoneCommand {
    List,
    /// Add or change a milestone.
    Set {
        id: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        goal: Option<String>,
        #[arg(long)]
        body: Option<String>,
        #[arg(long)]
        body_file: Option<PathBuf>,
        /// planned, current or done.
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        position: Option<i64>,
        /// What shows it built: a built/ record, commits, test runs.
        #[arg(long)]
        evidence: Option<String>,
    },
}

#[derive(Subcommand)]
enum AuthorCommand {
    /// Count revisions recorded as you, from before specpnt told you from a
    /// script, as agent work, so agents may edit what they wrote. Asks for the
    /// project's name typed on a terminal; never offered to agents.
    Set {
        /// The recorded actor: `cli` (before the change) or `cli:terminal`.
        #[arg(long, value_parser = ["cli", "cli:terminal"])]
        from: String,
        /// What they count as: only `cli:script`, agent work.
        #[arg(long, value_parser = ["cli:script"])]
        to: String,
        /// Only revisions before this day (YYYY-MM-DD, UTC); now when left out.
        #[arg(long)]
        before: Option<String>,
        /// List what would change, by ID, and change nothing.
        #[arg(long)]
        plan: bool,
    },
}

#[derive(Subcommand)]
enum SettingsCommand {
    /// Print the settings.
    Show,
    /// Change them.
    Set {
        /// Commit after every change.
        #[arg(long, value_parser = ["on", "off"])]
        auto_commit: Option<String>,
    },
}

#[derive(Subcommand)]
enum DocumentCommand {
    List,
    /// Create or change a document.
    Set {
        slug: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        body: Option<String>,
        /// Read the body from a file (`-` for stdin).
        #[arg(long)]
        body_file: Option<PathBuf>,
        /// Its place in the read order.
        #[arg(long)]
        position: Option<i64>,
        /// Take it out of the read order.
        #[arg(long, conflicts_with = "position")]
        no_position: bool,
        /// When to read it: "before any TUI work".
        #[arg(long)]
        when: Option<String>,
        /// Text after what specpnt writes in a built-in document, such as
        /// the roadmap's closing sections.
        #[arg(long)]
        after: Option<String>,
        /// Read that text from a file (`-` for stdin).
        #[arg(long, conflicts_with = "after")]
        after_file: Option<PathBuf>,
        /// Refuse if someone changed it since this version.
        #[arg(long)]
        expect_version: Option<i64>,
    },
    /// Remove a document (revert brings it back).
    Remove {
        slug: String,
    },
}

fn main() -> ExitCode {
    let args = match Args::try_parse() {
        Ok(args) => args,
        // Help and the version go to stdout as clap prints them; a usage
        // error is one line, `specpnt: ...`, and exit 2 (convention 3.4, 6.3).
        Err(error) if !error.use_stderr() => {
            let _ = error.print();
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            let text = error.to_string();
            let first = text.lines().next().unwrap_or_default().trim_start_matches("error: ");
            eprintln!("specpnt: {first} (see --help)");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("specpnt: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn open(args: &Args, actor: &str) -> Result<Spec> {
    let cwd = std::env::current_dir()?;
    let actor = if actor == "cli" { spec::cli_actor() } else { actor };
    let mut spec = Spec::open(Home::find(args.spec.as_deref(), &cwd)?, actor)?;
    // A script running the CLI is held to what the person denied for this
    // spec, as an agent over MCP is (convention A20); the person at a
    // terminal is not.
    if actor == "cli:script"
        && let Ok(denied) = allow::denied(&spec.home.dir)
    {
        let off = |power: &str| denied.iter().any(|d| d == power);
        spec.write_power = !off("write");
        spec.owner_powers = !off("accept");
        spec.push_power = !off("push");
    }
    Ok(spec)
}

fn read_text(path: &Path) -> Result<String> {
    if path == Path::new("-") {
        let mut text = String::new();
        io::stdin().read_to_string(&mut text)?;
        Ok(text)
    } else {
        fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))
    }
}

fn body_of(body: Option<String>, file: Option<PathBuf>) -> Result<Option<String>> {
    match (body, file) {
        (Some(_), Some(_)) => bail!("give the body or a file, not both"),
        (Some(body), None) => Ok(Some(body)),
        (None, Some(file)) => Ok(Some(read_text(&file)?)),
        (None, None) => Ok(None),
    }
}

/// Arguments for a tool, leaving out what was not given.
fn arguments(pairs: Vec<(&str, Option<Value>)>) -> Value {
    let mut map = Map::new();
    for (key, value) in pairs {
        if let Some(value) = value {
            map.insert(key.to_string(), value);
        }
    }
    Value::Object(map)
}

fn s(value: Option<String>) -> Option<Value> {
    value.map(Value::String)
}

fn run(args: Args) -> Result<ExitCode> {
    let json_out = args.json;
    let message = args.message.clone().unwrap_or_default();
    let Some(command) = args.command.as_ref() else {
        return view(&args);
    };
    let paging = (args.limit, args.cursor.clone());
    // Every command that is an operation goes through the one table, so the
    // CLI and MCP give the same result (convention 1 and 6.1).
    let call = |spec: &mut Spec, name: &str, tool_args: Value| -> Result<ExitCode> {
        let mut tool_args = tool_args;
        if let Some(map) = tool_args.as_object_mut() {
            if !message.is_empty() && tools::find(name).is_some_and(|t| t.write) && name != "set_settings" {
                map.insert("message".into(), json!(message));
            }
            if let Some(limit) = paging.0 {
                map.insert("limit".into(), json!(limit));
            }
            if let Some(cursor) = &paging.1 {
                map.insert("cursor".into(), json!(cursor));
            }
        }
        let value = tools::run(spec, name, &tool_args)?;
        if json_out {
            print_json(&value);
        } else {
            print_value(name, &value);
        }
        // `check` with errors is a failure (convention 4).
        Ok(
            if name == "check" && value["result"]["errors"].as_u64().unwrap_or(0) > 0
                || value["errors"].as_u64().unwrap_or(0) > 0
            {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            },
        )
    };
    match command {
        Command::View => view(&args),
        Command::Init {
            project,
            name,
            owner,
            folder,
            git,
            remote,
            create_remote,
        } => {
            fs::create_dir_all(project)?;
            let (_, report) = Spec::init(
                project,
                InitOptions {
                    name: name.clone(),
                    owner: owner.clone(),
                    folder: folder.clone(),
                    git: *git,
                    remote: remote.clone(),
                    create_remote: create_remote.clone(),
                },
            )?;
            print_init(&report, json_out);
            Ok(ExitCode::SUCCESS)
        }
        Command::Install {
            target,
            remote,
            create_remote,
            scope,
            allow_content,
            deny_write,
            deny_accept,
            deny_push,
            run,
            replace,
        } => {
            if target == "git" {
                let spec = open(&args, "cli")?;
                let project = spec.home.project_dir().context("the spec has no parent folder")?;
                let folder = spec
                    .home
                    .dir
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| "spec".into());
                let name = spec.project()?.name;
                drop(spec);
                let (_, report) = Spec::init(
                    &project,
                    InitOptions {
                        name: Some(name),
                        owner: None,
                        folder,
                        git: true,
                        remote: remote.clone(),
                        create_remote: create_remote.clone(),
                    },
                )?;
                print_init(&report, args.json);
            } else {
                let scope = if scope == "project" {
                    install::Scope::Project
                } else {
                    install::Scope::User
                };
                let launch = install::Launch {
                    allow_content: *allow_content,
                    deny: [("write", *deny_write), ("accept", *deny_accept), ("push", *deny_push)]
                        .into_iter()
                        .filter_map(|(power, on)| on.then_some(power))
                        .collect(),
                };
                return install_harness(target, scope, &launch, *run, *replace, args.json);
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Overview => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "overview", json!({}))
        }
        Command::Status => {
            let mut spec = open(&args, "cli")?;
            // Where it is, for the person only: an agent is not told paths
            // or remote addresses (convention 5.2).
            if !json_out {
                println!("spec       {}", spec.home.dir.display());
                if let Some(remote) = git::remote_url(&spec.home.dir) {
                    println!("remote     {remote}");
                }
            }
            call(&mut spec, "status", json!({}))
        }
        Command::Requirement(command) => {
            let mut spec = open(&args, "cli")?;
            match command {
                RequirementCommand::List {
                    area,
                    status,
                    open,
                    milestone,
                    priority,
                    said,
                    query,
                } => call(
                    &mut spec,
                    "list_requirements",
                    arguments(vec![
                        ("area", s(area.clone())),
                        ("status", s(status.clone())),
                        ("open", open.then_some(json!(true))),
                        ("milestone", s(milestone.clone())),
                        ("priority", s(priority.clone())),
                        ("said", said.then_some(json!(true))),
                        ("query", s(query.clone())),
                    ]),
                ),
                RequirementCommand::Add {
                    area,
                    statement,
                    why,
                    priority,
                    milestone,
                    status,
                    said,
                    no_said,
                    note,
                    reason,
                    detail,
                    words,
                    paraphrased,
                    placement,
                    created,
                    dropped,
                    id,
                } => call(
                    &mut spec,
                    "add_requirement",
                    arguments(vec![
                        ("area", Some(json!(area))),
                        ("statement", Some(json!(statement))),
                        ("why", s(why.clone())),
                        ("priority", s(priority.clone())),
                        ("milestone", s(milestone.clone())),
                        ("status", s(status.clone())),
                        ("said", (*said || *no_said).then_some(json!(*said))),
                        ("note", s(note.clone())),
                        ("reason", s(reason.clone())),
                        ("detail", s(detail.clone())),
                        ("words", s(words.clone())),
                        ("paraphrased", paraphrased.then_some(json!(true))),
                        ("placement", s(placement.clone())),
                        ("created", s(created.clone())),
                        ("dropped", s(dropped.clone())),
                        ("id", s(id.clone())),
                    ]),
                ),
                RequirementCommand::Edit {
                    id,
                    statement,
                    why,
                    priority,
                    milestone,
                    note,
                    said,
                    no_said,
                    detail,
                    words,
                    paraphrased,
                    verbatim,
                    placement,
                    expect_version,
                } => call(
                    &mut spec,
                    "edit_requirement",
                    arguments(vec![
                        ("id", Some(json!(id))),
                        ("statement", s(statement.clone())),
                        ("why", s(why.clone())),
                        ("priority", s(priority.clone())),
                        ("milestone", s(milestone.clone())),
                        ("note", s(note.clone())),
                        ("said", (*said || *no_said).then_some(json!(*said))),
                        ("detail", s(detail.clone())),
                        ("words", s(words.clone())),
                        (
                            "paraphrased",
                            (*paraphrased || *verbatim).then_some(json!(*paraphrased)),
                        ),
                        ("placement", s(placement.clone())),
                        ("expect_version", expect_version.map(|v| json!(v))),
                    ]),
                ),
            }
        }
        Command::Show { key } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "show", json!({"key": key}))
        }
        Command::Accept { ids } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "accept", json!({"ids": ids}))
        }
        Command::Build { ids, note } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "build", json!({"ids": ids, "note": note}))
        }
        Command::Propose { ids } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "propose", json!({"ids": ids}))
        }
        Command::Drop { ids, reason } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "drop", json!({"ids": ids, "reason": reason}))
        }
        Command::Answer { id, by } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "answer", json!({"id": id, "by": by}))
        }
        Command::Area(command) => {
            let mut spec = open(&args, "cli")?;
            match command {
                AreaCommand::List => call(&mut spec, "list_areas", json!({})),
                AreaCommand::Add {
                    code,
                    title,
                    about,
                    position,
                } => call(
                    &mut spec,
                    "add_area",
                    arguments(vec![
                        ("code", Some(json!(code))),
                        ("title", Some(json!(title))),
                        ("about", s(about.clone())),
                        ("position", position.map(|p| json!(p))),
                    ]),
                ),
                AreaCommand::Edit {
                    code,
                    title,
                    about,
                    position,
                } => call(
                    &mut spec,
                    "edit_area",
                    arguments(vec![
                        ("code", Some(json!(code))),
                        ("title", s(title.clone())),
                        ("about", s(about.clone())),
                        ("position", position.map(|p| json!(p))),
                    ]),
                ),
            }
        }
        Command::Decision(command) => {
            let mut spec = open(&args, "cli")?;
            match command {
                DecisionCommand::List { status, query } => call(
                    &mut spec,
                    "list_decisions",
                    arguments(vec![("status", s(status.clone())), ("query", s(query.clone()))]),
                ),
                DecisionCommand::Add {
                    title,
                    body,
                    body_file,
                    question,
                    status,
                    supersedes,
                    links,
                    date,
                    id,
                } => {
                    let body = body_of(body.clone(), body_file.clone())?;
                    call(
                        &mut spec,
                        "add_decision",
                        arguments(vec![
                            ("title", Some(json!(title))),
                            ("body", s(body)),
                            ("question", question.then_some(json!(true))),
                            ("status", s(status.clone())),
                            ("supersedes", (!supersedes.is_empty()).then(|| json!(supersedes))),
                            ("links", (!links.is_empty()).then(|| json!(links))),
                            ("date", s(date.clone())),
                            ("id", s(id.clone())),
                        ]),
                    )
                }
                DecisionCommand::Edit {
                    id,
                    title,
                    body,
                    body_file,
                    status,
                    links,
                    no_links,
                    expect_version,
                    force,
                } => {
                    let body = body_of(body.clone(), body_file.clone())?;
                    call(
                        &mut spec,
                        "edit_decision",
                        arguments(vec![
                            ("id", Some(json!(id))),
                            ("title", s(title.clone())),
                            ("body", s(body)),
                            ("status", s(status.clone())),
                            ("links", (!links.is_empty() || *no_links).then(|| json!(links))),
                            ("expect_version", expect_version.map(|v| json!(v))),
                            ("force", force.then_some(json!(true))),
                        ]),
                    )
                }
            }
        }
        Command::Note(NoteCommand::Add { id, text, date }) => {
            let mut spec = open(&args, "cli")?;
            call(
                &mut spec,
                "add_note",
                arguments(vec![
                    ("id", Some(json!(id))),
                    ("text", Some(json!(text))),
                    ("date", s(date.clone())),
                ]),
            )
        }
        Command::Milestone(command) => {
            let mut spec = open(&args, "cli")?;
            match command {
                MilestoneCommand::List => call(&mut spec, "list_milestones", json!({})),
                MilestoneCommand::Set {
                    id,
                    title,
                    goal,
                    body,
                    body_file,
                    status,
                    position,
                    evidence,
                } => {
                    let body = body_of(body.clone(), body_file.clone())?;
                    call(
                        &mut spec,
                        "set_milestone",
                        arguments(vec![
                            ("id", Some(json!(id))),
                            ("title", s(title.clone())),
                            ("goal", s(goal.clone())),
                            ("body", s(body)),
                            ("status", s(status.clone())),
                            ("position", position.map(|p| json!(p))),
                            ("evidence", s(evidence.clone())),
                        ]),
                    )
                }
            }
        }
        Command::Document(command) => {
            let mut spec = open(&args, "cli")?;
            match command {
                DocumentCommand::List => call(&mut spec, "list_documents", json!({})),
                DocumentCommand::Set {
                    slug,
                    title,
                    body,
                    body_file,
                    position,
                    no_position,
                    when,
                    after,
                    after_file,
                    expect_version,
                } => {
                    let body = body_of(body.clone(), body_file.clone())?;
                    let after = body_of(after.clone(), after_file.clone())?;
                    let position = if *no_position {
                        Some(Value::Null)
                    } else {
                        position.map(|o| json!(o))
                    };
                    call(
                        &mut spec,
                        "set_document",
                        arguments(vec![
                            ("slug", Some(json!(slug))),
                            ("title", s(title.clone())),
                            ("body", s(body)),
                            ("position", position),
                            ("when", s(when.clone())),
                            ("after", s(after)),
                            ("expect_version", expect_version.map(|v| json!(v))),
                        ]),
                    )
                }
                DocumentCommand::Remove { slug } => call(&mut spec, "remove_document", json!({"slug": slug})),
            }
        }
        Command::Project(ProjectCommand::Set { name, owner }) => {
            let mut spec = open(&args, "cli")?;
            call(
                &mut spec,
                "set_project",
                arguments(vec![("name", s(name.clone())), ("owner", s(owner.clone()))]),
            )
        }
        Command::Log { key, kind } => {
            let mut spec = open(&args, "cli")?;
            call(
                &mut spec,
                "log",
                arguments(vec![("key", s(key.clone())), ("kind", s(kind.clone()))]),
            )
        }
        Command::Revert { revision } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "revert", json!({"revision": revision}))
        }
        Command::Search { query } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "search", json!({"query": query}))
        }
        Command::Check => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "check", json!({}))
        }
        Command::Apply { operations: file } => {
            let mut spec = open(&args, "cli")?;
            let text = read_text(file)?;
            let ops: Vec<Value> = serde_json::from_str(&text).context("apply takes a JSON list of operations")?;
            call(&mut spec, "apply", json!({"operations": ops}))
        }
        Command::Tools => {
            if json_out {
                print_json(&json!({"tools": tools::TOOLS.iter().map(tools::manifest).collect::<Vec<_>>()}));
                return Ok(ExitCode::SUCCESS);
            }
            for tool in tools::TOOLS {
                let schema = tools::schema(tool);
                let names: Vec<String> = schema["properties"]
                    .as_object()
                    .map(|m| {
                        m.keys()
                            .map(|k| {
                                if tool.required.contains(&k.as_str()) {
                                    k.clone()
                                } else {
                                    format!("[{k}]")
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let kind = if tool.write { "write" } else { "read " };
                println!("{kind}  {:<20} {}", tool.name, names.join(" "));
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Export => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "export", json!({}))
        }
        Command::Render { take_over, force } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "render", json!({"take_over": take_over, "force": force}))
        }
        Command::Sync { push } => {
            let mut spec = open(&args, "cli")?;
            call(&mut spec, "sync", json!({"push": push}))
        }
        Command::Author(AuthorCommand::Set { from, to, before, plan }) => {
            let before_ms = match before {
                Some(day) => {
                    specpnt::time::day_start(day).with_context(|| format!("`{day}` is not a date: YYYY-MM-DD"))?
                }
                None => specpnt::time::now_ms(),
            };
            let mut spec = open(&args, "cli")?;
            let (count, released) = spec.author_plan(from, before_ms)?;
            if *plan {
                let items: Vec<Value> = released
                    .iter()
                    .map(|(kind, key)| json!({"kind": kind, "key": key}))
                    .collect();
                let value = json!({"result": {"revisions": count, "items": items}});
                if json_out {
                    print_json(&value);
                } else {
                    println!(
                        "{count} revisions recorded as {from} before {} would count as {to}; agents could then edit:",
                        specpnt::time::stamp(before_ms)
                    );
                    for (kind, key) in &released {
                        println!("  {kind} {key}");
                    }
                }
                return Ok(ExitCode::SUCCESS);
            }
            // Counting the person's revisions as an agent's lifts the guard
            // on them: the person's to do, typed, at a terminal (SAFE-006).
            let name = spec.project()?.name;
            eprintln!(
                "This counts {count} revisions recorded as {from} before {} as agent work: agents may then edit \
                 {} items. Nothing is rewritten, and the marking can be reverted.",
                specpnt::time::stamp(before_ms),
                released.len()
            );
            typed_name(&name, "go ahead", "specpnt author set")?;
            let ((count, key), outcome) = spec.change("", |s| s.set_author(from, to, before_ms))?;
            let value = tools::compact(json!({"result": {"marking": key, "revisions": count},
                                              "changed": {"commit": outcome.commit}}));
            if json_out {
                print_json(&value);
            } else {
                println!("{key}: {count} revisions now count as {to}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Rebuild { to_journal } => {
            let mut spec = open(&args, "cli")?;
            // Rebuilding changes the stored data without a revision (SAFE-005).
            let name = spec.project()?.name;
            eprintln!(
                "{}",
                if *to_journal {
                    "This writes revisions only the database has back into the journal."
                } else {
                    "This rebuilds the database from the journal, dropping what only the database had."
                }
            );
            typed_name(&name, "go ahead", "specpnt rebuild")?;
            let (count, files) = if *to_journal {
                (spec.restore_journal()?, None)
            } else {
                (spec.rebuild_from_journal()?, Some(spec.render(false, false)?))
            };
            let value = tools::compact(json!({"result": {"revisions": count, "to_journal": to_journal},
                                              "changed": {"files": files}}));
            if json_out {
                print_json(&value);
            } else if *to_journal {
                println!("{count} revisions written back to the journal");
            } else {
                println!("{count} revisions replayed from the journal");
                print_changed(&value);
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Settings(command) => {
            let mut spec = open(&args, "cli")?;
            match command {
                SettingsCommand::Show => call(&mut spec, "show_settings", json!({})),
                SettingsCommand::Set { auto_commit } => call(
                    &mut spec,
                    "set_settings",
                    arguments(vec![("auto_commit", auto_commit.as_ref().map(|v| json!(v == "on")))]),
                ),
            }
        }
        Command::Config(command) => config(&args, command, json_out),
        Command::Mcp {
            allow_content,
            allow_write: _,
            allow_accept: _,
            allow_push: _,
            deny_write,
            deny_accept,
            deny_push,
        } => {
            // With no spec found, start anyway and let every tool say to
            // run `specpnt init` (convention A17): no powers apply, and
            // nothing is written.
            // So is a spec that cannot be opened, such as a journal a merge
            // left with conflict markers: the server starts, and every tool
            // answers what the person does about it.
            // The folder the answer may name: the spec found, else the one asked for.
            let mut folder = args.spec.clone().or_else(specpnt::home::named_spec);
            let opened = Home::find(args.spec.as_deref(), &std::env::current_dir()?).and_then(|home| {
                folder = Some(home.dir.clone());
                Spec::open(home, "mcp")
            });
            let spec = match opened {
                Ok(spec) => spec,
                Err(error) => {
                    let mut server = mcp::Server::without_spec(format!("{error:#}"), folder.as_deref());
                    server.serve(io::stdin().lock(), io::stdout().lock())?;
                    return Ok(ExitCode::SUCCESS);
                }
            };
            // Write, accept and push are on unless denied, at launch or by
            // the person for this spec; content is granted by the launch
            // flag and the allowance together (convention A20, A19). A power
            // that cannot be given here is withheld and said, never dropped
            // silently; one registration serves every project, so it does
            // not stop the server.
            let mut withheld: Vec<String> = Vec::new();
            let (allowed, denied) = match allow::load() {
                Ok(entries) => {
                    let entry = allow::find(&entries, &spec.home.dir);
                    (
                        entry.map(|e| e.allow.clone()).unwrap_or_default(),
                        entry.map(|e| e.deny.clone()).unwrap_or_default(),
                    )
                }
                Err(_) => {
                    // A denial that cannot be read is not lifted: nothing is on.
                    withheld.push(
                        "the person's allowance file could not be read, so no power is given here: the person \
                         checks it with `specpnt config show`"
                            .into(),
                    );
                    (Vec::new(), allow::ON_BY_DEFAULT.iter().map(|p| p.to_string()).collect())
                }
            };
            let denied_here = |power: &str| denied.iter().any(|d| d == power);
            let flag_denied = |power: &str| match power {
                "write" => *deny_write,
                "accept" => *deny_accept,
                _ => *deny_push,
            };
            let content = *allow_content && allowed.iter().any(|a| a == "content");
            if *allow_content && !content && withheld.is_empty() {
                withheld.push(
                    "content granted at launch but not allowed for this spec, so not given here: the person \
                     allows it with `specpnt config set spec --allow content` in the project (they type its name)"
                        .into(),
                );
            }
            let by_person: Vec<&str> = allow::ON_BY_DEFAULT
                .iter()
                .copied()
                .filter(|p| denied_here(p) && !flag_denied(p))
                .collect();
            if !by_person.is_empty() && !withheld.iter().any(|w| w.contains("could not be read")) {
                withheld.push(format!("{} denied by the person for this spec", by_person.join(", ")));
            }
            let on = |power: &str| !flag_denied(power) && !denied_here(power);
            let mut push = on("push");
            if push && git::remote_url(&spec.home.dir).is_none() {
                push = false;
                withheld.push("push is on, but this spec has no remote, so it is not given here".into());
            }
            let mut server = mcp::Server::new(
                spec,
                mcp::Powers {
                    content,
                    write: on("write"),
                    accept: on("accept"),
                    push,
                },
            );
            server.withheld(withheld);
            server.serve(io::stdin().lock(), io::stdout().lock())?;
            Ok(ExitCode::SUCCESS)
        }
    }
}

/// The person types the project's name on a terminal before something that
/// grants trust or changes stored data directly (convention 8.7). Never
/// `--yes`, and never possible without a terminal, so never over MCP.
fn typed_name(name: &str, what: &str, command: &str) -> Result<()> {
    if !io::stdin().is_terminal() {
        bail!("`{command}` asks for the project's name typed on a terminal: run it in one");
    }
    eprint!("Type the project's name ({name}) to {what}: ");
    read_typed_name(name, io::stdin().lock())
}

/// The line typed after the prompt must be the project's name. Apart from
/// the terminal check so a test can type into it.
fn read_typed_name(name: &str, mut input: impl io::BufRead) -> Result<()> {
    let mut typed = String::new();
    input.read_line(&mut typed)?;
    if typed.trim() != name {
        bail!("left as it was: what was typed is not `{name}`");
    }
    Ok(())
}

/// A spec named on the command line, or the one found from here.
fn spec_dir(args: &Args, named: &Option<PathBuf>) -> Result<Home> {
    let cwd = std::env::current_dir()?;
    match named {
        Some(path) if Home::at(path.join("spec")).exists() => Ok(Home::at(path.join("spec"))),
        Some(path) => Home::find(Some(path), &cwd),
        None => Home::find(args.spec.as_deref(), &cwd),
    }
}

/// Per-user setup (convention 4). Allowing a power grants trust, so it
/// asks for the project's name typed on a terminal, never `--yes` (8.7).
fn config(args: &Args, command: &ConfigCommand, json_out: bool) -> Result<ExitCode> {
    let show = |value: Value| {
        if json_out {
            print_json(&value);
        } else if let Some(entries) = value["items"].as_array() {
            if entries.is_empty() {
                println!("no spec allows agent powers");
            }
            for e in entries {
                println!(
                    "{}  allow {}",
                    str_of(e, "spec"),
                    e["allow"].as_array().map_or(String::new(), |a| {
                        a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" ")
                    })
                );
            }
        } else {
            println!(
                "{}  allow {}",
                str_of(&value, "spec"),
                Some(
                    value["allow"]
                        .as_array()
                        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "))
                        .unwrap_or_default()
                )
                .filter(|a| !a.is_empty())
                .unwrap_or_else(|| "nothing".into())
            );
        }
    };
    let entry = |e: &allow::Entry| json!({"spec": e.spec, "allow": e.allow, "deny": e.deny});
    match command {
        ConfigCommand::Path => {
            let dir = allow::dir()?;
            if json_out {
                print_json(&json!({"path": dir.display().to_string()}));
            } else {
                println!("{}", dir.display());
            }
        }
        ConfigCommand::List => {
            let entries = allow::load()?;
            show(json!({"items": entries.iter().map(entry).collect::<Vec<_>>()}));
        }
        ConfigCommand::Show { spec } => {
            let home = spec_dir(args, spec)?;
            let entries = allow::load()?;
            let found = allow::find(&entries, &home.dir).cloned().unwrap_or(allow::Entry {
                spec: allow::key(&home.dir),
                allow: Vec::new(),
                deny: Vec::new(),
            });
            show(entry(&found));
        }
        ConfigCommand::Set {
            spec,
            allow: powers,
            deny,
        } => {
            let home = spec_dir(args, spec)?;
            let name = Spec::open(home.clone(), "cli")?.project()?.name;
            if let Some(deny) = deny {
                let off: Vec<&String> = deny.iter().filter(|p| *p != "none").collect();
                if off.is_empty() {
                    eprintln!(
                        "Agents on {} will have write, accept and push, as by default.",
                        home.dir.display()
                    );
                } else {
                    eprintln!(
                        "Agents on {} will not have {}, whatever they are started with.",
                        home.dir.display(),
                        off.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(", ")
                    );
                }
                if powers.is_none() {
                    typed_name(&name, "change it", "specpnt config set")?;
                    show(entry(&allow::set_denied(&home.dir, deny)?));
                    return Ok(ExitCode::SUCCESS);
                }
            }
            let powers = powers.clone().unwrap_or_default();
            // The list is the whole allowance; `none` allows nothing (C4).
            let powers: Vec<String> = powers.iter().filter(|p| *p != "none").cloned().collect();
            if powers.is_empty() {
                eprintln!("Agents on {} will be allowed no powers.", home.dir.display());
            } else {
                eprintln!(
                    "Agents started with --allow-{} on {} will be able to {}.",
                    powers.join(" --allow-"),
                    home.dir.display(),
                    powers
                        .iter()
                        .map(|p| match p.as_str() {
                            "content" => "read the spec's text",
                            "write" => "change and remove what exists",
                            "push" => "push the spec's repository",
                            _ => "accept requirements and decisions",
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            typed_name(&name, "allow it", "specpnt config set")?;
            if let Some(deny) = deny {
                allow::set_denied(&home.dir, deny)?;
            }
            show(entry(&allow::set(&home.dir, &powers)?));
        }
        ConfigCommand::Remove { spec, yes } => {
            let home = spec_dir(args, spec)?;
            if !yes {
                if !io::stdin().is_terminal() {
                    bail!("say --yes, or run it in a terminal to be asked");
                }
                eprint!("Stop allowing agent powers on {}? [y/N] ", home.dir.display());
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                if !answer.trim().eq_ignore_ascii_case("y") {
                    bail!("left as it was");
                }
            }
            let removed = allow::remove(&home.dir)?;
            if json_out {
                print_json(&json!({"removed": removed}));
            } else {
                println!("{}", if removed { "removed" } else { "it allowed nothing" });
            }
        }
        ConfigCommand::Check => {
            let entries = allow::load()?;
            let gone: Vec<&str> = entries
                .iter()
                .filter(|e| !Home::at(PathBuf::from(&e.spec)).exists())
                .map(|e| e.spec.as_str())
                .collect();
            if json_out {
                print_json(&json!({"errors": gone.len(), "missing": gone}));
            } else if gone.is_empty() {
                println!("every listed spec is there");
            } else {
                for g in &gone {
                    println!("error    {g} is not a spec any more (`specpnt config remove {g}`)");
                }
            }
            if !gone.is_empty() {
                return Ok(ExitCode::FAILURE);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// The viewer records its changes as the person's, so it starts only
/// where the CLI would count the person as present too: input and output
/// both a terminal (audit 6, A16).
fn viewer_may_start(input_is_terminal: bool, output_is_terminal: bool) -> Result<()> {
    if !input_is_terminal || !output_is_terminal {
        bail!("the viewer needs a terminal for its input and output; see `specpnt --help` for the commands");
    }
    Ok(())
}

fn view(args: &Args) -> Result<ExitCode> {
    // Bare `specpnt` where there is no spec is a usage error (convention 3.3).
    let cwd = std::env::current_dir()?;
    let home = match Home::find(args.spec.as_deref(), &cwd) {
        Ok(home) => home,
        Err(error) => {
            eprintln!("specpnt: {error:#} (see --help)");
            return Ok(ExitCode::from(2));
        }
    };
    viewer_may_start(io::stdin().is_terminal(), io::stdout().is_terminal())?;
    let mut spec = Spec::open(home, "tui")?;
    tui::run(&mut spec)?;
    Ok(ExitCode::SUCCESS)
}

/// What `init` and `install git` did: JSON with --json, else lines.
/// Said after an init that made no git repository: git is not made unasked
/// (GIT-001), so the person is told in one line how to add it.
const NO_GIT_YET: &str = "no git repository was made: add one with `specpnt init --git`, or `specpnt install git`";

/// `install` for an agent harness (convention A21): print the line, or
/// with `--run` perform exactly it.
fn install_harness(
    target: &str,
    scope: install::Scope,
    launch: &install::Launch,
    run: bool,
    replace: bool,
    json_out: bool,
) -> Result<ExitCode> {
    let snippet = install::snippet_for(target, scope, launch)?;
    let line = install::claude_line(scope, launch);
    let report = |result: &str, said: Option<String>| {
        if json_out {
            let value = json!({
                "target": target,
                "scope": scope.name(),
                "line": (target == "mcp-claude-code").then(|| line.clone()),
                "allowance": launch.allowance(),
                "result": result,
                "said": said,
            });
            println!("{value}");
        } else {
            if let Some(said) = &said {
                println!("{said}");
            }
            if result == "printed" {
                print!("{snippet}");
            } else if let Some(allowance) = launch.allowance() {
                println!("To let agents read a spec's text, run this in its project: {allowance}");
            }
        }
    };
    if !run {
        report("printed", None);
        return Ok(ExitCode::SUCCESS);
    }
    if target != "mcp-claude-code" {
        bail!("--run registers with Claude Code only; for {target}, paste what `specpnt install {target}` prints");
    }
    let folder = std::env::current_dir()?;
    match install::run_claude(scope, launch, replace, &folder)? {
        Ok(ran) => {
            let args = launch.args().join(" ");
            let (result, said) = match ran.outcome {
                install::Outcome::Registered => (
                    "registered",
                    format!(
                        "Registered specpnt with Claude Code at {} scope, as `specpnt {args}`.",
                        scope.name()
                    ),
                ),
                install::Outcome::Replaced => (
                    "replaced",
                    format!(
                        "Replaced specpnt's registration with Claude Code at {} scope, now `specpnt {args}`.",
                        scope.name()
                    ),
                ),
                install::Outcome::Unchanged => (
                    "unchanged",
                    format!(
                        "specpnt is already registered with Claude Code at {} scope as `specpnt {args}`; nothing changed.",
                        scope.name()
                    ),
                ),
            };
            let said = match ran.shadowed_by {
                Some(note) => format!("{said} {note}"),
                None => said,
            };
            report(result, Some(said));
            Ok(ExitCode::SUCCESS)
        }
        Err(install::Refused::NoClaude) => {
            println!("{line}");
            eprintln!(
                "error: `claude` was not found on PATH, so nothing was registered; run the line above once Claude Code is installed."
            );
            Ok(ExitCode::FAILURE)
        }
        Err(install::Refused::Different { existing }) => {
            eprintln!(
                "error: specpnt is already registered with Claude Code at {} scope as `{existing}`, not `specpnt {}`; nothing changed (add --replace to replace it).",
                scope.name(),
                launch.args().join(" ")
            );
            Ok(ExitCode::FAILURE)
        }
    }
}

fn print_init(report: &Value, json_out: bool) {
    let no_git = report.get("git").is_none();
    if json_out {
        print_json(report);
        // A note, so on stderr: stdout holds the result alone (convention 6.1).
        if no_git {
            eprintln!("{NO_GIT_YET}");
        }
        return;
    }
    println!("spec: {}", report["spec"].as_str().unwrap_or_default());
    for key in ["git", "remote", "remote_note", "ignored", "commit"] {
        if let Some(value) = report.get(key).and_then(Value::as_str) {
            println!("{key}: {value}");
        }
    }
    if let Some(files) = report.get("unmanaged_files").and_then(Value::as_array) {
        println!(
            "{} files here were not written by specpnt and are left as they are. Bring their content in with \
             specpnt (see `specpnt tools` and `specpnt apply`), then `specpnt render --take-over` to replace the \
             ones specpnt also writes.",
            files.len()
        );
    }
    if no_git {
        println!("{NO_GIT_YET}");
    }
}

/// Compact JSON, alone on stdout (convention 6.1 and 7.6).
fn print_json(value: &Value) {
    println!("{}", serde_json::to_string(value).unwrap_or_default());
}

/// RFC 3339 from JSON, as people read it: `YYYY-MM-DD HH:MM:SS`.
fn text_time(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .replacen('T', " ", 1)
        .trim_end_matches('Z')
        .to_string()
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn requirement_line(r: &Value) -> String {
    // Where it is placed: its milestone, or else its standing slot or phase.
    let milestone = str_of(r, "milestone");
    let placed = if milestone.is_empty() {
        str_of(r, "placement")
    } else {
        milestone
    };
    let at = if placed.is_empty() {
        String::new()
    } else {
        format!("@{placed}")
    };
    let said = if r["said"].as_bool().unwrap_or(false) {
        " [said]"
    } else {
        ""
    };
    format!(
        "{:<10} {:<9} {:<10} {}{said}",
        str_of(r, "id"),
        str_of(r, "status"),
        format!("{}{at}", str_of(r, "priority")),
        str_of(r, "statement")
    )
}

fn print_history(history: &Value) {
    if let Some(items) = history.as_array().filter(|h| !h.is_empty()) {
        println!("\nhistory:");
        for h in items {
            println!(
                "  {}  {:<4} {}  ({})",
                text_time(&h["time"]),
                str_of(h, "actor"),
                str_of(h, "message"),
                spec::short(str_of(h, "revision"))
            );
        }
    }
}

/// Text for a tool's result, for a person at a terminal.
fn print_result(tool: &str, result: &Value) {
    let empty = Vec::new();
    let items = result["items"].as_array().or(result.as_array()).unwrap_or(&empty);
    match tool {
        "list_requirements" => {
            for r in items {
                println!("{}", requirement_line(r));
            }
            if items.is_empty() {
                println!("no requirements match");
            }
        }
        "add_requirement" | "edit_requirement" => println!("{}", requirement_line(result)),
        "accept" | "build" | "propose" | "drop" => {
            for r in items {
                if r.get("statement").is_some() {
                    println!("{}", requirement_line(r));
                } else {
                    println!(
                        "{:<10} {:<9} {}",
                        str_of(r, "id"),
                        str_of(r, "status"),
                        str_of(r, "title")
                    );
                }
            }
        }
        "show" => match str_of(result, "kind") {
            "requirement" => print_result("show_requirement", result),
            "decision" => print_result("show_decision", result),
            "milestone" => print_result("show_milestone", result),
            "area" => {
                println!("{} — {}\n", str_of(result, "code"), str_of(result, "title"));
                if !str_of(result, "about").is_empty() {
                    println!("{}\n", str_of(result, "about"));
                }
                for r in result["requirements"].as_array().unwrap_or(&empty) {
                    println!("{}", requirement_line(r));
                }
            }
            "document" => println!("# {}\n\n{}", str_of(result, "title"), str_of(result, "body")),
            _ => print_json(result),
        },
        "show_requirement" => {
            let r: Option<model::Requirement> = serde_json::from_value(result.clone()).ok();
            if let Some(r) = r {
                print!("{}", render::requirement_entry(&r));
                println!(
                    "  area {} · version {} · created {}",
                    r.area, result["version"], r.created
                );
            }
            print_history(&result["history"]);
        }
        "list_decisions" => {
            for d in items {
                println!(
                    "{:<6} {:<10} {}  {}",
                    str_of(d, "id"),
                    str_of(d, "status"),
                    str_of(d, "date"),
                    str_of(d, "title")
                );
            }
        }
        "show_decision" | "add_decision" | "edit_decision" | "add_note" => {
            println!("{} — {}", str_of(result, "id"), str_of(result, "title"));
            println!("{} · {}", str_of(result, "status"), str_of(result, "date"));
            if let Some(by) = result.get("superseded_by").and_then(Value::as_str) {
                println!("superseded by {by}");
            }
            if tool == "show_decision" && !str_of(result, "body").is_empty() {
                println!("\n{}", str_of(result, "body"));
            }
            print_history(&result["history"]);
        }
        "list_milestones" => {
            for m in items {
                let c = &m["counts"];
                println!(
                    "{:<4} {:<8} {}  ({} built, {} accepted, {} proposed)",
                    str_of(m, "id"),
                    str_of(m, "status"),
                    str_of(m, "title"),
                    c["built"],
                    c["accepted"],
                    c["proposed"]
                );
            }
        }
        "show_milestone" => {
            println!(
                "{} — {} ({})",
                str_of(result, "id"),
                str_of(result, "title"),
                str_of(result, "status")
            );
            if !str_of(result, "goal").is_empty() {
                println!("goal: {}", str_of(result, "goal"));
            }
            if !str_of(result, "body").is_empty() {
                println!("\n{}", str_of(result, "body"));
            }
            println!();
            for r in result["requirements"].as_array().unwrap_or(&empty) {
                println!("{}", requirement_line(r));
            }
        }
        "list_areas" => {
            for a in items {
                let c = &a["counts"];
                println!(
                    "{:<8} {}  ({} built, {} accepted, {} proposed)",
                    str_of(a, "code"),
                    str_of(a, "title"),
                    c["built"],
                    c["accepted"],
                    c["proposed"]
                );
            }
        }
        "list_documents" => {
            for d in items {
                let order = d["position"].as_i64().map_or("-".to_string(), |p| p.to_string());
                println!("{order:>3}  {:<28} {}", str_of(d, "file"), str_of(d, "title"));
            }
        }
        "log" => {
            for h in items {
                println!(
                    "{}  {:<4} {:<7} {:<12} {}  ({})",
                    text_time(&h["time"]),
                    str_of(h, "actor"),
                    str_of(h, "op"),
                    str_of(h, "key"),
                    str_of(h, "message"),
                    spec::short(str_of(h, "revision"))
                );
            }
        }
        "search" => {
            for h in items {
                println!(
                    "{:<12} {:<14} {}",
                    str_of(h, "kind"),
                    str_of(h, "key"),
                    str_of(h, "title")
                );
            }
            if items.is_empty() {
                println!("nothing found");
            }
        }
        "overview" => print_overview(result),
        "set_document" => println!("{} ({})", path_of(str_of(result, "slug")), str_of(result, "title")),
        "add_area" | "edit_area" => println!("{} — {}", str_of(result, "code"), str_of(result, "title")),
        "set_milestone" => println!(
            "{} — {} ({})",
            str_of(result, "id"),
            str_of(result, "title"),
            str_of(result, "status")
        ),
        "revert" => println!(
            "reverted {} ({} {})",
            str_of(result, "revision"),
            str_of(result, "op"),
            str_of(result, "key")
        ),
        "status" => print_status(result),
        "check" => {
            let found = result["findings"].as_array().unwrap_or(&empty);
            if found.is_empty() {
                println!("nothing to report");
            }
            for f in found {
                println!(
                    "{:<7}  {:<22}  {}",
                    str_of(f, "level"),
                    str_of(f, "key"),
                    str_of(f, "message")
                );
            }
        }
        "apply" => println!(
            "{} operations applied",
            result["results"].as_array().map_or(0, Vec::len)
        ),
        "show_settings" | "set_settings" => println!(
            "auto-commit  {}",
            if result["auto_commit"].as_bool().unwrap_or(false) {
                "on"
            } else {
                "off"
            }
        ),
        "render" | "sync" => {
            if result["pushed"].as_bool().unwrap_or(false) {
                println!("pushed");
            }
        }
        "remove_document" | "set_project" => {}
        _ => print_json(result),
    }
}

fn print_status(s: &Value) {
    let c = &s["requirements"];
    println!("project    {}", str_of(s, "project"));
    println!(
        "items      {} requirements ({} proposed, {} accepted of which {} standing, {} built, {} dropped), {} decisions, {} milestones, {} documents",
        ["proposed", "accepted", "built", "dropped"]
            .iter()
            .filter_map(|k| c[k].as_u64())
            .sum::<u64>(),
        c["proposed"],
        c["accepted"],
        c["standing"],
        c["built"],
        c["dropped"],
        s["decisions"],
        s["milestones"],
        s["documents"]
    );
    println!("revisions  {}", s["revisions"]);
    match s["files_not_matching"].as_array() {
        Some(stale) => println!(
            "files      {} do not match the database: {} (`specpnt check` says why)",
            stale.len(),
            stale.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
        ),
        None => println!("files      match the database"),
    }
    if let Some(n) = s["files_not_owned"].as_u64().filter(|n| *n > 0) {
        println!("own files  {n} files are the person's own, left alone");
    }
    let g = &s["git"];
    if g.is_object() {
        let remote = if g["remote"].as_bool().unwrap_or(false) {
            ""
        } else {
            " (no remote)"
        };
        let ab = match (g["ahead"].as_u64(), g["behind"].as_u64()) {
            (Some(a), Some(b)) => format!(", {a} ahead, {b} behind"),
            _ => String::new(),
        };
        println!("git        {}{remote}{ab}", str_of(g, "branch"));
        match g["uncommitted"].as_u64().filter(|n| *n > 0) {
            Some(n) => println!("           {n} uncommitted changes"),
            None => println!("           clean"),
        }
    } else {
        println!("git        not a repository (`specpnt install git`)");
    }
    println!(
        "settings   auto-commit {}",
        if s["auto_commit"].as_bool().unwrap_or(false) {
            "on"
        } else {
            "off"
        }
    );
}

fn print_overview(o: &Value) {
    let empty = Vec::new();
    println!("{} — {}", str_of(&o["project"], "name"), str_of(o, "spec"));
    let c = &o["requirements"];
    println!(
        "requirements: {} proposed, {} accepted, {} built, {} dropped",
        c["proposed"], c["accepted"], c["built"], c["dropped"]
    );
    if let Some(current) = o["current_milestone"].as_str() {
        println!("current milestone: {current}");
    }
    println!("\nread order:");
    for (i, d) in o["read_order"].as_array().unwrap_or(&empty).iter().enumerate() {
        let when = str_of(d, "when");
        let when = if when.is_empty() {
            String::new()
        } else {
            format!(" — {when}")
        };
        println!("  {}. {} ({}){when}", i + 1, str_of(d, "title"), str_of(d, "file"));
    }
    let areas = o["areas"].as_array().unwrap_or(&empty);
    if !areas.is_empty() {
        println!("\nareas:");
        for a in areas {
            let c = &a["counts"];
            println!(
                "  {:<8} {}  ({} open, {} built)",
                str_of(a, "code"),
                str_of(a, "title"),
                c["proposed"].as_u64().unwrap_or(0) + c["accepted"].as_u64().unwrap_or(0)
                    - c["standing"].as_u64().unwrap_or(0),
                c["built"]
            );
        }
    }
    let open = o["open_decisions"].as_array().unwrap_or(&empty);
    if !open.is_empty() {
        println!("\nwaiting on a decision:");
        for d in open {
            println!(
                "  {:<6} {:<9} {}",
                str_of(d, "id"),
                str_of(d, "status"),
                str_of(d, "title")
            );
        }
    }
}

/// What a write changed, for a person. Notes go to stderr (convention 6.2).
fn print_changed(value: &Value) {
    let changed = &value["changed"];
    let empty = Vec::new();
    let list = |key: &str| changed["files"][key].as_array().unwrap_or(&empty).clone();
    for path in list("written") {
        println!("wrote {}", path.as_str().unwrap_or_default());
    }
    for path in list("removed") {
        println!("removed {}", path.as_str().unwrap_or_default());
    }
    for path in list("kept_edited") {
        eprintln!(
            "note: kept {}: edited by hand (--force replaces it)",
            path.as_str().unwrap_or_default()
        );
    }
    let unowned = list("kept_unowned");
    if !unowned.is_empty() {
        let names: Vec<&str> = unowned.iter().filter_map(Value::as_str).collect();
        eprintln!(
            "note: left {} files specpnt did not write: {} (`specpnt render --take-over` replaces them)",
            names.len(),
            names.join(", ")
        );
    }
    if changed.get("changes").is_none() && changed.get("files").is_none() && changed.get("commit").is_none() {
        println!("nothing changed");
    }
    if let Some(commit) = changed["commit"].as_str() {
        println!("committed {commit}");
    }
    for note in value["notes"].as_array().unwrap_or(&empty) {
        eprintln!("note: {}", note.as_str().unwrap_or_default());
    }
}

/// Text for an operation's result, for a person at a terminal.
fn print_value(name: &str, value: &Value) {
    if tools::find(name).is_some_and(|t| t.write) {
        print_result(name, &value["result"]);
        print_changed(value);
    } else {
        print_result(name, value);
        if let Some(next) = value["next_cursor"].as_str() {
            eprintln!("note: more follow: --cursor {next}");
        }
    }
}

#[cfg(test)]
mod tests {
    /// Audit 6 (9): the viewer is the person only with a terminal on both
    /// sides, as the CLI is with one for its input.
    #[test]
    fn the_viewer_starts_only_with_a_terminal_for_input_and_output() {
        assert!(super::viewer_may_start(true, true).is_ok());
        assert!(super::viewer_may_start(false, true).is_err());
        assert!(super::viewer_may_start(true, false).is_err());
    }

    use super::read_typed_name;

    /// SAFE-005, SAFE-009: the name typed must be the project's own.
    #[test]
    fn only_the_projects_name_typed_goes_ahead() {
        let refused = read_typed_name("demo", "demi\n".as_bytes()).unwrap_err();
        assert!(refused.to_string().contains("left as it was"), "{refused}");
        assert!(read_typed_name("demo", "".as_bytes()).is_err(), "nothing typed");
        read_typed_name("demo", "demo\r\n".as_bytes()).unwrap();
    }
}
