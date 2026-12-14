use std::io::Read;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};

use crate::{agent, inbox};
use crate::ipc::{self, Bind, Request};
use crate::store::{Actor, DecisionStatus, FlowStatus, Kind, Log, State, unprocessed};

#[derive(Parser)]
#[command(version, about = "Decision & operator-todo board for agent workflows")]
#[command(args_conflicts_with_subcommands = true)]
pub struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
    /// Shorthand for `todai open FILE...`.
    files: Vec<PathBuf>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Open FILEs in the board window: new tabs if it is running, otherwise
    /// start it in the background. No FILE just raises (or starts) the window.
    /// With --server, FILEs are boards on that server: NAME, PROJECT/NAME, or id (all if none).
    Open {
        files: Vec<PathBuf>,
        /// Run the window in this process instead of detaching.
        #[arg(long, conflicts_with = "server")]
        foreground: bool,
        /// Open boards from a todai server, e.g. http://host:7341.
        #[arg(long)]
        server: Option<String>,
        /// The server's token (`todai-server token` on it); saved for next
        /// time. Defaults to the saved one, or $TODAI_TOKEN.
        #[arg(long, requires = "server")]
        token: Option<String>,
    },
    /// Serve boards over HTTP to remote frontends; same as `todai-server`.
    Serve(todai_server::Args),
    /// List the tabs open in the running window.
    Tabs,

    /// [agent] Start using a board: creates `.agents/todai/NAME.jsonl` at the repo
    /// root (NAME defaults to `board`), opens it, and prints its path.
    Attach {
        name: Option<String>,
        /// Don't open the window.
        #[arg(long)]
        no_window: bool,
        /// Use board NAME on this todai server instead of a file (for agents
        /// on another machine); the operator creates it there first.
        #[arg(long)]
        server: Option<String>,
        /// An agent token for --server (`todai-server device add NAME --agent`
        /// there); saved for later commands. `$TODAI_AGENT_TOKEN` works too.
        #[arg(long, requires = "server")]
        token: Option<String>,
    },
    /// [agent] Print how an agent should use todai.
    Guide,
    /// Decision memory for this project: remember decisions, find them again.
    #[command(subcommand)]
    Memory(crate::memory::Cmd),
    /// Install todai into your coding agents, at the scope you choose.
    /// Interactive without flags; shows every change before making it.
    Setup {
        /// Agents to set up (repeat or comma separate).
        #[arg(long = "agent", value_enum, value_delimiter = ',')]
        agents: Vec<crate::agent::setup::Agent>,
        #[arg(long, value_enum)]
        scope: Option<crate::agent::setup::Scope>,
        /// Don't ask for confirmation.
        #[arg(long)]
        yes: bool,
        /// Only show what would change.
        #[arg(long)]
        dry_run: bool,
        /// Undo what setup installed (all, or only the given --agent).
        #[arg(long)]
        remove: bool,
    },
    /// Internal: agent hook entry points, e.g. `todai hook claude stop`.
    #[command(hide = true)]
    Hook { agent: String, event: String },
    /// Internal: the detached window process.
    #[command(name = "__gui", hide = true)]
    Gui { files: Vec<PathBuf> },

    /// [agent] Ask the operator to decide something. Prints the new id.
    AddDecision {
        file: PathBuf,
        /// Short form, ideally under 80 chars.
        title: String,
        #[arg(short, long)]
        context: Option<String>,
        /// Quick-pick answer; repeatable.
        #[arg(short, long = "option")]
        options: Vec<String>,
        /// Only while the operator is away: the answer you assume, so you
        /// can go on; they audit it when back.
        #[arg(long)]
        assume: Option<String>,
        /// With --assume: decisions whose answer led to this question
        /// (repeat, or comma separate).
        #[arg(long, value_delimiter = ',', requires = "assume")]
        after: Vec<String>,
    },
    /// [agent] While the operator is away: assume an answer to a pending
    /// decision and go on. They audit it when back.
    Assume {
        file: PathBuf,
        id: String,
        text: String,
        /// Decisions whose answer led to this question (repeat, or comma separate).
        #[arg(long, value_delimiter = ',')]
        after: Vec<String>,
    },
    /// [agent] Ask the operator to do something by hand. Prints the new id.
    AddTodo {
        file: PathBuf,
        title: String,
        #[arg(short, long)]
        context: Option<String>,
    },
    /// [agent] Answer an elaboration request. TEXT is markdown; `-` or omitted reads stdin.
    Elaborate { file: PathBuf, rid: String, text: Option<String> },
    /// [agent] Retract a decision that is no longer needed.
    Withdraw { file: PathBuf, id: String },
    /// [agent] Print unprocessed operator updates and ack them.
    Inbox {
        file: PathBuf,
        #[arg(long)]
        no_ack: bool,
    },
    /// [agent] Mark operator updates as processed up to SEQ (default: latest).
    Ack {
        file: PathBuf,
        #[arg(long)]
        upto: Option<u64>,
    },
    /// [agent] Block until the operator updates FILE, then print like `inbox`.
    /// Exits 3 on timeout.
    Wait {
        file: PathBuf,
        /// Seconds; waits forever if omitted.
        #[arg(long)]
        timeout: Option<u64>,
        #[arg(long)]
        no_ack: bool,
    },
    /// [agent] The session's flow: activities the operator chose, as a tree.
    #[command(subcommand)]
    Flow(FlowCmd),
    /// Print the current board.
    Show {
        file: PathBuf,
        #[arg(long)]
        json: bool,
    },

    /// [operator] Resolve a decision.
    Resolve { file: PathBuf, id: String, text: String },
    /// [operator] Tell agents you are away (`on`) or back (`off`).
    Away {
        file: PathBuf,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// [operator] Reopen a resolved decision.
    Reopen { file: PathBuf, id: String },
    /// [operator] Mark a todo done.
    Done {
        file: PathBuf,
        id: String,
        #[arg(short, long)]
        note: Option<String>,
    },
    /// [operator] Mark a todo not done.
    Undone { file: PathBuf, id: String },
    /// [operator] Remove finished items (and their elaborations) from the board.
    Trash {
        file: PathBuf,
        #[arg(required = true)]
        ids: Vec<String>,
    },
    /// [operator] Request an elaboration on part of an item.
    Ask {
        file: PathBuf,
        target: String,
        selection: String,
        #[arg(short, long)]
        note: Option<String>,
        /// The elaboration (rN) this follows up on.
        #[arg(short, long)]
        parent: Option<String>,
    },
}

#[derive(Subcommand)]
enum FlowCmd {
    /// Add a node: an activity the operator chose. Prints its id (fN).
    /// It becomes active unless --parked.
    Add {
        file: PathBuf,
        /// What is being done, short.
        title: String,
        /// The node this one branched from.
        #[arg(short, long)]
        parent: Option<String>,
        /// Markdown: what and why, where it stands. Enough to pick it up again.
        #[arg(short, long)]
        summary: Option<String>,
        /// A board item (dN, tN) this came from or produced; repeatable.
        #[arg(short, long = "link")]
        links: Vec<String>,
        /// A file, branch or commit to look at; repeatable.
        #[arg(short = 'P', long = "pointer")]
        pointers: Vec<String>,
        /// Record it as set aside for later instead of starting it.
        #[arg(long)]
        parked: bool,
    },
    /// Replace a node's summary and add links or pointers.
    Update {
        file: PathBuf,
        id: String,
        #[arg(short, long)]
        summary: Option<String>,
        #[arg(short, long = "link")]
        links: Vec<String>,
        #[arg(short = 'P', long = "pointer")]
        pointers: Vec<String>,
    },
    /// Set a node active, parked, done or dropped.
    Status {
        file: PathBuf,
        id: String,
        #[arg(value_parser = parse_flow_status)]
        status: FlowStatus,
        #[arg(short, long)]
        note: Option<String>,
    },
}

fn parse_flow_status(s: &str) -> Result<FlowStatus, String> {
    FlowStatus::parse(s).ok_or_else(|| "one of active, parked, done, dropped".into())
}

pub fn run(cli: Cli) -> Result<()> {
    let cmd = cli.cmd.unwrap_or(Cmd::Open { files: cli.files, foreground: false, server: None, token: None });
    match cmd {
        Cmd::Open { files, server: Some(server), token, .. } => {
            let token = token.or_else(|| std::env::var("TODAI_TOKEN").ok().filter(|t| !t.is_empty()));
            open_remote(&server, token.as_deref(), &files)?
        }
        Cmd::Open { files, foreground, .. } => {
            let files = files.iter().map(std::path::absolute).collect::<std::io::Result<Vec<_>>>()?;
            for f in &files {
                crate::remote::register_local(f);
                todai_client::tracked::track(f);
            }
            if foreground {
                gui_main(files)?;
            } else {
                open(files)?;
            }
        }
        Cmd::Serve(args) => todai_server::run(args)?,
        Cmd::Gui { files } => gui_main(files)?,
        Cmd::Attach { name, server: Some(server), token, .. } => attach_remote(&server, token.as_deref(), name.as_deref())?,
        Cmd::Attach { name, no_window, .. } => {
            let path = agent::board_path(name.as_deref().unwrap_or("board"))?;
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
            crate::remote::register_local(&path);
            todai_client::tracked::track(&path);
            if !no_window && let Err(e) = open(vec![path.clone()]) {
                eprintln!("todai: could not open the window ({e:#}); the board still works");
            }
            println!("{}{}", agent::ATTACHED_MARKER, path.display());
            println!("Pass this path as BOARD to todai commands. How to use it: `todai guide`.");
        }
        Cmd::Guide => print!("{}", agent::GUIDE),
        Cmd::Memory(cmd) => crate::memory::run(cmd)?,
        Cmd::Setup { agents, scope, yes, dry_run, remove } => {
            agent::setup::run(agent::setup::Args { agents, scope, yes, dry_run, remove })?
        }
        Cmd::Hook { agent: a, event } => {
            // Hooks must never break the agent: report, but always succeed.
            let result = match a.as_str() {
                "claude" => agent::claude::run(&event),
                other => Err(anyhow::anyhow!("unknown agent {other}")),
            };
            if let Err(e) = result {
                eprintln!("todai hook: {e:#}");
            }
        }
        Cmd::Tabs => match ipc::send(&ipc::socket_path(), &Request::List)? {
            Some(r) => {
                for (i, t) in r.tabs.iter().enumerate() {
                    println!("{} {}", if i == r.active { "*" } else { " " }, t);
                }
            }
            None => println!("todai: window not running"),
        },

        Cmd::AddDecision { file, title, context, options, assume, after } => {
            let b = board(&file)?;
            if assume.is_some() {
                // Check before posting, so a refused assumption leaves no half-made decision.
                let (_, s) = b.load()?;
                if s.away.is_none() {
                    bail!("the operator is here: ask without --assume and wait for their answer");
                }
                if let Some(p) = after.iter().find(|p| s.decision(p).is_none()) {
                    bail!("--after {p}: no decision {p}");
                }
            }
            let e = b.append(Actor::Agent, |s| Ok(Kind::DecisionAdd { id: s.next_decision_id(), title, context, options }))?;
            print_id(&e.kind);
            if let (Some(text), Kind::DecisionAdd { id, .. }) = (assume, &e.kind) {
                let id = id.clone();
                b.append(Actor::Agent, |_| Ok(Kind::DecisionAssume { id, text, after }))?;
            }
        }
        Cmd::Assume { file, id, text, after } => {
            board(&file)?.append(Actor::Agent, |_| Ok(Kind::DecisionAssume { id, text, after }))?;
        }
        Cmd::AddTodo { file, title, context } => {
            let e = board(&file)?.append(Actor::Agent, |s| {
                Ok(Kind::TodoAdd { id: s.next_todo_id(), title, context })
            })?;
            print_id(&e.kind);
        }
        Cmd::Elaborate { file, rid, text } => {
            let text_md = match text.as_deref() {
                None | Some("-") => {
                    let mut s = String::new();
                    std::io::stdin().read_to_string(&mut s)?;
                    s
                }
                Some(t) => t.to_owned(),
            };
            if text_md.trim().is_empty() {
                bail!("empty elaboration");
            }
            board(&file)?.append(Actor::Agent, |_| Ok(Kind::ElabAdd { rid, text_md }))?;
        }
        Cmd::Withdraw { file, id } => {
            board(&file)?.append(Actor::Agent, |_| Ok(Kind::DecisionWithdraw { id }))?;
        }
        Cmd::Inbox { file, no_ack } => {
            if !print_inbox(&board(&file)?, !no_ack)? {
                println!("todai: no operator updates");
            }
        }
        Cmd::Ack { file, upto } => {
            board(&file)?.append(Actor::Agent, |s| Ok(Kind::Ack { upto_seq: upto.unwrap_or(s.last_seq) }))?;
        }
        Cmd::Wait { file, timeout, no_ack } => {
            let board = board(&file)?;
            // An away notice the agent already read must not leave it
            // blocked on answers that won't come soon.
            if let Some(since) = board.load()?.1.away {
                eprintln!(
                    "todai: the operator is away ({}): answers come only when they are back. \
                     Don't block on this: assume answers (`todai assume`) and go on.",
                    ago(since)
                );
            }
            let registered = agent::claude::register_waiter(std::path::Path::new(&board.label()));
            let deadline = timeout.map(|t| Instant::now() + Duration::from_secs(t));
            loop {
                if print_inbox(&board, !no_ack)? {
                    return Ok(());
                }
                let left = deadline.map_or(Duration::from_secs(25), |d| d.saturating_duration_since(Instant::now()));
                if left.is_zero() {
                    println!("todai: wait timed out");
                    drop(registered); // exit() skips destructors
                    std::process::exit(3);
                }
                let (_, state) = board.load()?;
                if let Err(e) = board.wait_after(state.last_seq, left.min(Duration::from_secs(25))) {
                    // A server that went away: keep waiting, as for a file.
                    eprintln!("todai: {e:#} (retrying)");
                    std::thread::sleep(Duration::from_secs(3));
                }
            }
        }
        Cmd::Flow(FlowCmd::Add { file, title, parent, summary, links, pointers, parked }) => {
            let status = if parked { FlowStatus::Parked } else { FlowStatus::Active };
            let e = board(&file)?.append(Actor::Agent, |s| {
                Ok(Kind::FlowAdd { id: s.next_flow_id(), title, parent, summary, links, pointers, status })
            })?;
            print_id(&e.kind);
        }
        Cmd::Flow(FlowCmd::Update { file, id, summary, links, pointers }) => {
            if summary.is_none() && links.is_empty() && pointers.is_empty() {
                bail!("nothing to update: give --summary, --link or --pointer");
            }
            board(&file)?.append(Actor::Agent, |_| Ok(Kind::FlowUpdate { id, summary, links, pointers }))?;
        }
        Cmd::Flow(FlowCmd::Status { file, id, status, note }) => {
            board(&file)?.append(Actor::Agent, |_| Ok(Kind::FlowStatus { id, status, note }))?;
        }
        Cmd::Show { file, json } => {
            let (_, state) = board(&file)?.load()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&state)?);
            } else {
                print!("{}", render(&state));
            }
        }

        Cmd::Away { file, state } => {
            log(&file)?.append(Actor::Operator, |_| Ok(Kind::Away { on: state == "on" }))?;
        }
        Cmd::Resolve { file, id, text } => {
            log(&file)?.append(Actor::Operator, |_| Ok(Kind::DecisionResolve { id, text }))?;
        }
        Cmd::Reopen { file, id } => {
            log(&file)?.append(Actor::Operator, |_| Ok(Kind::DecisionReopen { id }))?;
        }
        Cmd::Done { file, id, note } => {
            log(&file)?.append(Actor::Operator, |_| Ok(Kind::TodoDone { id, note }))?;
        }
        Cmd::Trash { file, ids } => {
            log(&file)?.append(Actor::Operator, |_| Ok(Kind::Trash { ids }))?;
        }
        Cmd::Undone { file, id } => {
            log(&file)?.append(Actor::Operator, |_| Ok(Kind::TodoUndone { id }))?;
        }
        Cmd::Ask { file, target, selection, note, parent } => {
            let e = log(&file)?.append(Actor::Operator, |s| {
                Ok(Kind::ElabRequest { rid: s.next_elab_id(), target, selection, note, parent })
            })?;
            print_id(&e.kind);
        }
    }
    Ok(())
}

/// Hands `files` to the running window, or starts one in the background.
fn open(files: Vec<PathBuf>) -> Result<()> {
    let socket = ipc::socket_path();
    let first = files.first().map_or(Request::Focus, |f| Request::Open { path: f.clone() });
    if ipc::send(&socket, &first)?.is_some() {
        for f in files.iter().skip(1) {
            ipc::send(&socket, &Request::Open { path: f.clone() })?;
        }
        return Ok(());
    }
    if crate::config::Config::load().frontend == crate::config::Frontend::Tui {
        bail!("no todai frontend is running; start `todai-tui` in a terminal (config.json has \"frontend\": \"tui\")");
    }
    spawn_window(&socket, &files)
}

/// Opens boards from a todai server in the window. `wanted` are board names
/// or ids; none means every board the server has.
fn open_remote(server: &str, token: Option<&str>, wanted: &[PathBuf]) -> Result<()> {
    let server = server.trim_end_matches('/');
    let client = match token {
        Some(t) => crate::remote::Client::new(server, t),
        None => crate::remote::client_for(server)
            .ok_or_else(|| anyhow::anyhow!("no token for {server}: pass --token (run `todai-server token` there)"))?,
    };
    client.check()?;
    let wanted: Vec<String> = wanted.iter().map(|w| w.to_string_lossy().into_owned()).collect();
    let picked = crate::remote::pick_boards(&client, &wanted)?;
    if let Some(t) = token {
        crate::remote::save_token(server, t)?;
    }
    open(Vec::new())?;
    hand_remote_to_window(&ipc::socket_path(), client.base(), picked, wanted.is_empty())
}

/// Tells the window on `socket` to open `picked` from `server`, and with
/// `follow`, to open the boards the server registers later too.
fn hand_remote_to_window(socket: &std::path::Path, server: &str, picked: Vec<todai_core::api::BoardInfo>, follow: bool) -> Result<()> {
    let known: Vec<String> = picked.iter().map(|b| b.id.clone()).collect();
    for b in picked {
        let req = Request::OpenRemote { server: server.to_owned(), board: b.id, name: b.name.clone() };
        if let Some(ipc::Reply { error: Some(e), .. }) = ipc::send(socket, &req)? {
            // A window from an older todai doesn't know remote boards.
            bail!("the window refused {}: {e}; restart it with `pkill -f 'todai __gui'`", b.name);
        }
    }
    // Without board names, the whole server: boards agents attach there
    // later open as tabs too.
    if follow {
        let req = Request::Follow { server: server.to_owned(), known };
        if let Some(ipc::Reply { error: Some(e), .. }) = ipc::send(socket, &req)? {
            bail!("the window won't follow {server}: {e}; restart it with `pkill -f 'todai __gui'`");
        }
    }
    Ok(())
}

/// Starts `todai __gui` in its own session so it outlives the caller (a
/// terminal or an agent's shell), then waits until it answers on the socket.
fn spawn_window(socket: &std::path::Path, files: &[PathBuf]) -> Result<()> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let log_path = crate::config::state_dir().map(|d| d.join("gui.log"));
    let stderr = match &log_path {
        Some(p) => {
            std::fs::create_dir_all(p.parent().unwrap())?;
            Stdio::from(std::fs::OpenOptions::new().create(true).append(true).open(p)?)
        }
        None => Stdio::null(),
    };
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("__gui").args(files).stdin(Stdio::null()).stdout(Stdio::null()).stderr(stderr);
    // SAFETY: setsid is async-signal-safe and touches no Rust state.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = cmd.spawn()?;

    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait()? {
            let hint = log_path.map(|p| format!("; see {}", p.display())).unwrap_or_default();
            bail!("window exited at startup ({status}){hint}");
        }
        if std::os::unix::net::UnixStream::connect(socket).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    bail!("window did not start within 5s");
}

/// The window process: claims the socket, or forwards to whoever has it.
fn gui_main(files: Vec<PathBuf>) -> Result<()> {
    let socket = ipc::socket_path();
    match ipc::bind(&socket)? {
        Bind::Listening(listener) => crate::gui::run(listener, socket, files),
        // Lost a startup race to another window; hand it our files.
        Bind::Taken => {
            for f in &files {
                ipc::send(&socket, &Request::Open { path: f.clone() })?;
            }
            Ok(())
        }
    }
}

fn log(file: &PathBuf) -> Result<Log> {
    if todai_client::board::parse_url(&file.to_string_lossy()).is_some() {
        bail!("operator commands work on board files; answer a server's boards in the window, the TUI or the web app");
    }
    Ok(Log::new(std::path::absolute(file)?))
}

/// A board file, or a board on a server (`http(s)://HOST:PORT/b/ID`), for
/// the agent commands.
fn board(file: &std::path::Path) -> Result<todai_client::board::Board> {
    todai_client::board::Board::open(&file.to_string_lossy())
}

/// `todai attach --server URL NAME`: an agent elsewhere uses board NAME on
/// that server. Prints the attached marker with the board's address, which
/// every agent command (and the hooks) take in place of a path.
fn attach_remote(server: &str, token: Option<&str>, name: Option<&str>) -> Result<()> {
    let server = crate::remote::normalize_url(server);
    if let Some(t) = token {
        crate::remote::save_agent_token(&server, t.trim())?;
    }
    let client = crate::remote::agent_client_for(&server)
        .ok_or_else(|| anyhow::anyhow!("no agent token for {server}: pass --token (`todai-server device add NAME --agent` there)"))?;
    client.check()?;
    let name = name.unwrap_or("board");
    let picked = crate::remote::pick_boards(&client, &[name.to_owned()])
        .map_err(|e| e.context(format!("ask the operator to create board {name} on {server} first")))?;
    let url = todai_client::board::remote_url(client.base(), &picked[0].id);
    println!("{}{url}", agent::ATTACHED_MARKER);
    println!("Pass this address as BOARD to todai commands. How to use it: `todai guide`.");
    Ok(())
}

fn print_id(kind: &Kind) {
    match kind {
        Kind::DecisionAdd { id, .. } | Kind::TodoAdd { id, .. } | Kind::FlowAdd { id, .. } => println!("{id}"),
        Kind::ElabRequest { rid, .. } => println!("{rid}"),
        _ => {}
    }
}

/// Prints unprocessed operator events, acking exactly the ones shown.
/// Returns whether there were any.
fn print_inbox(board: &todai_client::board::Board, ack: bool) -> Result<bool> {
    let (events, state) = board.load()?;
    let pending = unprocessed(&events, &state);
    let Some(upto) = pending.last().map(|e| e.seq) else {
        return Ok(false);
    };
    print!("{}", inbox::summarize(std::path::Path::new(&board.label()), &events, &pending));
    if ack {
        board.append(Actor::Agent, |_| Ok(Kind::Ack { upto_seq: upto }))?;
    }
    Ok(true)
}

/// `since` (Unix ms) as "for 12 min".
fn ago(since: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let min = now.saturating_sub(since) / 60_000;
    match min {
        0 => "for less than a minute".to_owned(),
        m if m < 120 => format!("for {m} min"),
        m => format!("for {} h", m / 60),
    }
}

fn render(s: &State) -> String {
    let mut out = String::new();
    if let Some(since) = s.away {
        out.push_str(&format!("Operator: AWAY {}\n", ago(since)));
    }
    let mut section = |name: &str, lines: Vec<String>| {
        out.push_str(name);
        out.push('\n');
        if lines.is_empty() {
            out.push_str("  (none)\n");
        }
        for l in lines {
            out.push_str("  ");
            out.push_str(&l);
            out.push('\n');
        }
    };
    // Threads in board order; follow-ups indented under their thread's first request.
    let elabs_for = |id: &str| -> Vec<String> {
        let mut threads = s.threads();
        threads.retain(|t| t[0].target == id);
        threads.reverse();
        threads
            .into_iter()
            .flat_map(|t| t.into_iter().enumerate())
            .map(|(i, r)| {
                let about = match &r.parent {
                    Some(p) => crate::inbox::quote(&r.selection, s.elab(p).and_then(|p| p.answer.as_deref()), p),
                    None => format!("\"{}\"", r.selection),
                };
                let indent = if i == 0 { "    > " } else { "      >> " };
                let answer = r.answer.as_deref().map_or("(waiting for agent)", str::trim);
                format!("{indent}[{}] {about}: {answer}", r.rid)
            })
            .collect()
    };

    let mut pending = Vec::new();
    let mut made = Vec::new();
    for d in &s.decisions {
        match &d.status {
            DecisionStatus::Pending if d.assumed.is_some() => {
                let a = d.assumed.as_ref().unwrap();
                let mut l = format!("{}  {}", d.id, d.title);
                if !d.options.is_empty() {
                    l.push_str(&format!("  [{}]", d.options.join(" | ")));
                }
                l.push_str(&format!("  (assumed while away: {})", a.text));
                if !a.after.is_empty() {
                    l.push_str(&format!(" (after {})", a.after.join(", ")));
                }
                pending.push(l);
                pending.extend(elabs_for(&d.id));
            }
            DecisionStatus::Pending => {
                let mut l = format!("{}  {}", d.id, d.title);
                if !d.options.is_empty() {
                    l.push_str(&format!("  [{}]", d.options.join(" | ")));
                }
                pending.push(l);
                pending.extend(elabs_for(&d.id));
            }
            DecisionStatus::Resolved { text, .. } => made.push(format!("{}  {}: {text}", d.id, d.title)),
            DecisionStatus::Withdrawn => made.push(format!("{}  {}  (withdrawn)", d.id, d.title)),
        }
    }
    let mut todos = Vec::new();
    let mut done = Vec::new();
    for t in &s.todos {
        match &t.done {
            None => {
                todos.push(format!("{}  {}", t.id, t.title));
                todos.extend(elabs_for(&t.id));
            }
            Some(note) => done.push(match note {
                Some(n) => format!("{}  {} ({n})", t.id, t.title),
                None => format!("{}  {}", t.id, t.title),
            }),
        }
    }
    section("Decisions", pending);
    section("Todos", todos);
    section("Decisions made", made);
    section("Done", done);
    if !s.flows.is_empty() {
        out.push_str("Flow\n");
        for l in todai_core::flow::render(s).lines() {
            out.push_str("  ");
            out.push_str(l);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// `todai open --server URL [BOARD]` minus starting a window: pick the
    /// boards on a real server, then hand them to a stand-in window.
    #[test]
    fn open_server_picks_boards_and_hands_them_to_the_window() {
        let dir = tempfile::tempdir().unwrap();
        let board = |name: &str| {
            let log = Log::new(dir.path().join(format!("{name}.jsonl")));
            log.append(Actor::Agent, |_| Ok(Kind::TodoAdd { id: "t1".into(), title: "x".into(), context: None })).unwrap();
            log.path().to_owned()
        };
        let (a, b) = (board("alpha"), board("beta"));
        let cfg = todai_server::Config { listen: "127.0.0.1:0".into(), dir: dir.path().join("server"), boards: vec![a, b.clone()] };
        let server = todai_server::Server::bind(&cfg).unwrap().spawn();
        let client = crate::remote::Client::new(&format!("http://{}", server.addr), &server.token);
        client.check().unwrap();

        let sock = dir.path().join("s.sock");
        let ipc::Bind::Listening(l) = ipc::bind(&sock).unwrap() else { panic!("socket free") };
        let (tx, rx) = mpsc::channel::<ipc::Incoming>();
        ipc::serve(l, tx, || {});
        let (seen_tx, seen) = mpsc::channel();
        std::thread::spawn(move || {
            for (req, reply) in rx {
                seen_tx.send(req).unwrap();
                reply.send(ipc::Reply::ok()).unwrap();
            }
        });

        // One board by name: opened, not followed.
        let picked = crate::remote::pick_boards(&client, &["beta".into()]).unwrap();
        hand_remote_to_window(&sock, client.base(), picked, false).unwrap();
        let beta = todai_core::api::board_id(&b);
        assert_eq!(seen.recv().unwrap(), Request::OpenRemote { server: client.base().into(), board: beta.clone(), name: "beta".into() });

        // The whole server: both boards, then follow with both known.
        let picked = crate::remote::pick_boards(&client, &[]).unwrap();
        hand_remote_to_window(&sock, client.base(), picked, true).unwrap();
        let reqs: Vec<Request> = (0..3).map(|_| seen.recv().unwrap()).collect();
        assert!(matches!(&reqs[2], Request::Follow { known, .. } if known.len() == 2 && known.contains(&beta)), "{reqs:?}");
        assert!(crate::remote::pick_boards(&client, &["gamma".into()]).is_err());
    }
}
