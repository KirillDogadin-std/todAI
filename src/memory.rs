//! `todai memory ...`: the decision memory from the command line. The store
//! is `crates/todai-memory`; this is argument parsing, finding the project's
//! database, and reading the card text agents pipe in.

use std::ffi::OsString;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use todai_memory::{Actor, CardDraft, Class, Memory, SearchHit, Source, embed, format};

use crate::agent;

#[derive(Subcommand)]
pub enum Cmd {
    /// [agent] Remember a decision as a card; prints its id. Long fields come
    /// on stdin as markdown sections: `## Context` and `## Why` (required),
    /// `## Applies`, `## Not when`, `## Rejected`.
    Add {
        /// One line, at most 120 characters: the decision itself.
        #[arg(long)]
        gist: String,
        /// axiom (must always hold; an agent's is only proposed), context
        /// (holds in situations like this one), or one_off.
        #[arg(long, default_value = "context")]
        class: String,
        /// 1-5 short phrases to find it by (repeat, or comma separate).
        /// Reuse existing ones: `todai memory keys`.
        #[arg(long = "key", value_delimiter = ',', required = true)]
        keys: Vec<String>,
        /// The board item it was decided in: `d39`, or `BOARD/d39` when
        /// several boards have that id.
        #[arg(long)]
        from: Option<String>,
        /// Record it as the operator's (an axiom is then active at once).
        #[arg(long)]
        operator: bool,
        /// Keep this key even though it is close to an existing one (repeat,
        /// or comma separate). `add` names the close keys when it refuses.
        #[arg(long = "new-key", value_delimiter = ',')]
        new_keys: Vec<String>,
        /// Cards this one replaces (comma separated): merge several cards on
        /// one decision into this one. They drop out of search; nothing is
        /// deleted.
        #[arg(long, value_delimiter = ',')]
        replaces: Vec<String>,
    },
    /// [agent] Add keys to a card: typically the wording that missed it,
    /// when a later wording found it, so the next search finds it at once.
    Key {
        /// The card (a unique prefix works).
        id: String,
        /// Phrases to add (each its own argument, or comma separated).
        #[arg(required = true, value_delimiter = ',')]
        keys: Vec<String>,
        /// Record it as the operator's.
        #[arg(long)]
        operator: bool,
        /// Keep this key even though it is close to an existing one.
        #[arg(long = "new-key", value_delimiter = ',')]
        new_keys: Vec<String>,
    },
    /// Print a card in full. A unique prefix of the id works.
    Show {
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// [agent] Cards whose keys are near any of these short phrases (2-6
    /// words each), best first. Try 2-3 phrasings of the same question.
    Find {
        #[arg(required = true)]
        phrases: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Score recall against test questions (default
    /// `.agents/todai/memory-eval.md`): found at the first wording, within 3.
    Eval {
        file: Option<PathBuf>,
        /// A wording finds the card when it is among this many hits.
        #[arg(long, default_value_t = 3)]
        top: usize,
    },
    /// Every key in use, with how many cards have it.
    Keys {
        #[arg(long)]
        json: bool,
    },
    /// Find the decisions people made in a GitHub or GitLab project's issues
    /// and pull/merge requests, as a file of cards to review. Needs python3
    /// and `gh` or `glab`; `--help` lists the options.
    #[command(disable_help_flag = true)]
    Mine {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },
    /// Add the reviewed cards of a file written by `mine`.
    #[command(disable_help_flag = true)]
    Apply {
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<OsString>,
    },
}

/// The mining tool. A script, because it runs once per project and is
/// mostly prompts and calls to other programs; it also works on its own.
const MINE: &str = include_str!("../scripts/mine-decisions.py");

/// Becomes the mining script. Only returns if python3 can't be started.
fn mine(command: &str, args: &[OsString]) -> Result<()> {
    use std::os::unix::process::CommandExt;
    // -I: `-c` would otherwise import modules from the current directory,
    // which is somebody's project.
    let err = std::process::Command::new("python3")
        .args(["-I", "-c", MINE, command])
        .args(args)
        .env("TODAI_EXE", std::env::current_exe()?)
        .exec();
    Err(err).context("`todai memory mine` and `apply` need python3")
}

pub fn run(cmd: Cmd) -> Result<()> {
    match &cmd {
        Cmd::Mine { args } => return mine("mine", args),
        Cmd::Apply { args } => return mine("apply", args),
        _ => {}
    }
    let root = project_root()?;
    let path = todai_memory::path_for(&root).context("no state directory: set HOME or XDG_STATE_HOME")?;
    let mut memory = Memory::open(&path)?;
    match cmd {
        Cmd::Add { gist, class, keys, from, operator, new_keys, replaces } => {
            let mut draft = sections(&read_stdin()?)?;
            draft.class = Some(Class::parse(&class)?);
            draft.gist = gist;
            draft.keys = keys;
            let source = from.map(|f| source(&root, &f)).transpose()?;
            let actor = if operator { Actor::Operator } else { Actor::Agent };
            let (card, snaps) = memory.remember(draft, actor, source, embed::default(), &new_keys, &replaces)?;
            for s in &snaps {
                eprintln!("key {:?} is the existing {:?} ({:.2}): used that", s.from, s.to, s.similarity);
            }
            println!("{}", card.id);
            if !replaces.is_empty() {
                eprintln!("{}: replaces {}", card.id, replaces.join(", "));
            }
            if card.status == todai_memory::Status::Proposed {
                eprintln!("{}: proposed; an axiom holds once the operator confirms it", card.id);
            }
        }
        Cmd::Key { id, keys, operator, new_keys } => {
            let actor = if operator { Actor::Operator } else { Actor::Agent };
            let (card, added, snaps) = memory.add_keys(&id, &keys, actor, None, embed::default(), &new_keys)?;
            for s in &snaps {
                eprintln!("key {:?} is the existing {:?} ({:.2}): used that", s.from, s.to, s.similarity);
            }
            if added.is_empty() {
                println!("{}: already has these keys ({})", card.id, card.keys.join(", "));
            } else {
                println!("{}: added {} (keys now: {})", card.id, added.join(", "), card.keys.join(", "));
            }
        }
        Cmd::Show { id, json } => {
            let card = memory.card(&id)?;
            let hits: Vec<SearchHit> =
                card.iter().map(|c| SearchHit { card: c.id.clone(), key: None, score: None }).collect();
            log(&mut memory, "show", std::slice::from_ref(&id), &hits);
            let Some(card) = card else { bail!("no card {id}") };
            if json {
                println!("{}", serde_json::to_string_pretty(&card)?);
            } else {
                println!("{}", format::full(&card));
            }
        }
        Cmd::Find { phrases, json } => {
            let hits = memory.recall(&phrases, embed::default())?;
            let logged: Vec<SearchHit> = hits
                .iter()
                .map(|h| {
                    let best = h.via.iter().max_by(|a, b| a.2.total_cmp(&b.2));
                    SearchHit { card: h.card.id.clone(), key: best.map(|v| v.1.clone()), score: best.map(|v| v.2) }
                })
                .collect();
            log(&mut memory, "find", &phrases, &logged);
            if json {
                println!("{}", serde_json::to_string_pretty(&hits)?);
            } else if hits.is_empty() {
                // Not an error: "nothing decided about this yet" is an answer.
                println!("no key near these phrases: nothing remembered about this; `todai memory keys` lists the keys");
            } else {
                let blocks: Vec<String> = hits
                    .iter()
                    .map(|h| {
                        let via: Vec<String> = h.via.iter().map(|(p, k, s)| format!("{p:?} → {k} ({s:.2})")).collect();
                        format!("{}\n  via: {}", format::hit_block(&h.card), via.join("; "))
                    })
                    .collect();
                println!("{}", blocks.join("\n\n"));
            }
        }
        Cmd::Eval { file, top } => {
            let file = file.unwrap_or_else(|| root.join(".agents/todai/memory-eval.md"));
            let md = std::fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
            let qs = crate::memory_eval::parse(&md)?;
            let out = crate::memory_eval::run(&mut memory, &qs, top)?;
            print!("{}", crate::memory_eval::report(&out, top));
        }
        Cmd::Keys { json } => {
            let keys = memory.keys()?;
            if json {
                println!("{}", serde_json::to_string_pretty(&keys)?);
            } else {
                for (k, n) in keys {
                    println!("{n:>3}  {k}");
                }
            }
        }
        Cmd::Mine { .. } | Cmd::Apply { .. } => unreachable!("handled above, without opening the memory"),
    }
    Ok(())
}

/// Records a search in the memory's log. A failure is reported but never
/// fails the search: the answer matters more than the statistics.
fn log(memory: &mut Memory, op: &str, phrases: &[String], hits: &[SearchHit]) {
    let session = std::env::var("TODAI_SESSION").ok().filter(|s| !s.is_empty());
    if let Err(e) = memory.log_search(op, phrases, hits, session.as_deref(), Some(&guide_version())) {
        eprintln!("todai: could not log this search: {e:#}");
    }
}

/// A short hash of the agent guide built into this binary, so the log can
/// compare recall before and after a guide change.
pub fn guide_version() -> String {
    let h = agent::GUIDE.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3));
    format!("{:08x}", h >> 32)
}

/// The repo the current directory is in, else the directory itself: the
/// same root `todai attach` puts boards under.
fn project_root() -> Result<PathBuf> {
    let cwd = std::env::current_dir()?;
    Ok(agent::repo_root(&cwd).unwrap_or(cwd))
}

fn read_stdin() -> Result<String> {
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Ok(String::new());
    }
    let mut s = String::new();
    stdin.read_to_string(&mut s)?;
    Ok(s)
}

/// Splits `## Heading` sections into the card's long fields.
fn sections(md: &str) -> Result<CardDraft> {
    let mut draft = CardDraft::default();
    let mut current: Option<&mut String> = None;
    let mut preamble = String::new();
    for line in md.lines() {
        if let Some(h) = line.strip_prefix("## ") {
            let field = match h.trim().to_lowercase().replace(['-', '_'], " ").as_str() {
                "context" => &mut draft.context,
                "applies" | "applies when" => &mut draft.applies,
                "not when" => &mut draft.not_when,
                "why" => &mut draft.why,
                "rejected" | "alternatives" => &mut draft.rejected,
                other => bail!("unknown section `## {other}`: use Context, Why, Applies, Not when, Rejected"),
            };
            if !field.is_empty() {
                bail!("section `## {}` appears twice", h.trim());
            }
            // Nonempty marks the section as seen; trimmed by validation.
            field.push('\n');
            current = Some(field);
            continue;
        }
        let target = match current.as_deref_mut() {
            Some(f) => f,
            None => &mut preamble,
        };
        target.push_str(line);
        target.push('\n');
    }
    if !preamble.trim().is_empty() {
        bail!("text before the first section; start with `## Context`");
    }
    Ok(draft)
}

/// `d39` or `BOARD/d39` → where the card came from. A bare id is looked up
/// in the project's boards; item ids restart on every board, so the one
/// where it changed last wins (the decision just made).
fn source(root: &Path, from: &str) -> Result<Source> {
    let (board, item) = match from.rsplit_once('/') {
        Some((b, i)) => (Some(b.to_owned()), i.to_owned()),
        None => (None, from.to_owned()),
    };
    if !item.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) || item.len() < 2 {
        bail!("--from {from}: expected a board item like d39 or BOARD/d39");
    }
    let board = match board {
        Some(b) => {
            if !board_file(root, &b).is_file() {
                bail!("--from {from}: no board {b} in {}", root.join(".agents/todai").display());
            }
            b
        }
        None => infer_board(root, &item)?.with_context(|| format!("--from {item}: no board in this project has {item}"))?,
    };
    Ok(Source { board: Some(board), item: Some(item), session: None })
}

fn board_file(root: &Path, name: &str) -> PathBuf {
    root.join(".agents/todai").join(format!("{name}.jsonl"))
}

fn infer_board(root: &Path, item: &str) -> Result<Option<String>> {
    let Ok(dir) = std::fs::read_dir(root.join(".agents/todai")) else { return Ok(None) };
    let mut best: Option<(u64, String)> = None;
    for entry in dir.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "jsonl") {
            continue;
        }
        let Ok(events) = crate::store::Log::new(path.clone()).load() else { continue };
        let last = events
            .iter()
            .filter(|e| serde_json::to_value(&e.kind).is_ok_and(|v| v.get("id").and_then(|i| i.as_str()) == Some(item)))
            .map(|e| e.ts)
            .max();
        if let Some(ts) = last
            && best.as_ref().is_none_or(|(b, _)| ts > *b)
        {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            best = Some((ts, name));
        }
    }
    Ok(best.map(|(_, name)| name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_fill_the_long_fields() {
        let d = sections("## Context\nA board app.\n\n## Why\nMemory.\n## Not-when\nOn a server.\n").unwrap();
        assert_eq!((d.context.trim(), d.why.trim(), d.not_when.trim()), ("A board app.", "Memory.", "On a server."));
        assert!(sections("hello\n## Context\nx").is_err(), "preamble");
        assert!(sections("## Context\nx\n## Context\ny").is_err(), "twice");
        assert!(format!("{:#}", sections("## Pros\nx").unwrap_err()).contains("unknown section"));
        assert_eq!(sections("").unwrap(), CardDraft::default());
    }

    #[test]
    fn from_finds_the_board_where_the_item_changed_last() {
        use crate::store::{Actor as By, Kind, Log};
        let dir = tempfile::tempdir().unwrap();
        let add = |board: &str, id: &str| {
            Log::new(board_file(dir.path(), board))
                .append(By::Agent, |_| Ok(Kind::TodoAdd { id: id.into(), title: "x".into(), context: None }))
                .unwrap();
        };
        std::fs::create_dir_all(dir.path().join(".agents/todai")).unwrap();
        add("old", "t1");
        std::thread::sleep(std::time::Duration::from_millis(5));
        add("new", "t1");
        add("old", "t2");
        let src = |f: &str| source(dir.path(), f).map(|s| (s.board.unwrap(), s.item.unwrap()));
        assert_eq!(src("t1").unwrap(), ("new".into(), "t1".into()));
        assert_eq!(src("t2").unwrap(), ("old".into(), "t2".into()));
        assert_eq!(src("old/t1").unwrap(), ("old".into(), "t1".into()));
        assert!(src("t9").is_err());
        assert!(src("nope/t1").is_err());
        assert!(src("39").is_err());
    }
}
