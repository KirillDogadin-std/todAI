//! Decision memory: an append-only event store in SQLite.
//!
//! One database per project, under `$XDG_STATE_HOME/todai/memory/`
//! ([`path_for`]). Every change is an [`Event`] row appended by
//! [`Memory::append`] in its own transaction; rows are never updated or
//! deleted (triggers refuse it), so the reasoning behind a decision can't be
//! rewritten. Current state (cards, keys, edges) is derived from events.
//!
//! This crate doesn't depend on the rest of todai, so other programs can
//! use it as is. The database's schema is internal: read it through this
//! crate.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

mod card;
pub mod embed;
pub mod format;
mod recall;
mod schema;
#[cfg(test)]
mod tests;

pub use card::{Card, CardDraft, Class, MAX_GIST, MAX_KEYS, MAX_KEYS_TOTAL, Status, normalize_key};
pub use recall::{Hit, Snap};

/// How long a writer waits for another connection's transaction to finish
/// before giving up with `SQLITE_BUSY`.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Actor {
    Agent,
    Operator,
}

impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Actor::Agent => "agent",
            Actor::Operator => "operator",
        }
    }

    pub(crate) fn parse(s: &str) -> Result<Actor> {
        match s {
            "agent" => Ok(Actor::Agent),
            "operator" => Ok(Actor::Operator),
            _ => bail!("unknown actor {s:?}"),
        }
    }
}

/// Where an event came from, as far as the writer knows.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Source {
    /// The board, by name (`splitter` for `.agents/todai/splitter.jsonl`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    /// The board item it was decided in (`d39`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    /// The agent session, if the agent knows its id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

/// An event to append; the store assigns `seq` and `ts`.
#[derive(Clone, Debug, PartialEq)]
pub struct NewEvent {
    pub actor: Actor,
    /// The card it is about; `None` for events about the store itself.
    pub card: Option<String>,
    /// What happened (`created`, `retired`, ...). Event kinds and their
    /// payloads are defined by the steps that introduce cards.
    pub kind: String,
    pub payload: serde_json::Value,
    pub source: Option<Source>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Event {
    pub seq: i64,
    /// Milliseconds since the Unix epoch.
    pub ts: i64,
    pub actor: Actor,
    pub card: Option<String>,
    pub kind: String,
    pub payload: serde_json::Value,
    pub source: Option<Source>,
}

/// One logged search: what was asked and what came back.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Search {
    pub seq: i64,
    /// Milliseconds since the Unix epoch.
    pub ts: i64,
    /// `find` (phrases → hits) or `show` (one id → that card).
    pub op: String,
    pub phrases: Vec<String>,
    pub hits: Vec<SearchHit>,
    /// Who searched, if the caller knows (an agent session id).
    pub session: Option<String>,
    /// The agent guide's version when it ran.
    pub guide: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub card: String,
    /// The key that led there and its similarity; none for `show`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f32>,
}

pub struct Memory {
    conn: Connection,
    path: PathBuf,
}

impl Memory {
    /// Opens the database at `path`, creating it (and its directory) if
    /// needed, and brings its schema up to date.
    pub fn open(path: &Path) -> Result<Memory> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        }
        let mut conn = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // WAL: readers never block the writer, and a crash can't corrupt
        // committed events. NORMAL sync is durable with WAL except for the
        // last transactions on power loss, which is fine for this data.
        set_wal(&conn).with_context(|| format!("{}: switch to WAL", path.display()))?;
        conn.execute_batch("PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;")?;
        schema::migrate(&mut conn).with_context(|| format!("migrate {}", path.display()))?;
        Ok(Memory { conn, path: path.to_owned() })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Appends one event in its own transaction and returns it as stored.
    pub fn append(&mut self, e: NewEvent) -> Result<Event> {
        // IMMEDIATE takes the write lock up front, so two writers queue on
        // busy_timeout instead of one failing on lock upgrade.
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let event = insert_event(&tx, e)?;
        tx.commit()?;
        Ok(event)
    }

    /// Records a new card: one `created` event, plus the derived rows that
    /// make it findable, in one transaction. An axiom an agent writes is
    /// stored as `proposed` until the operator confirms it.
    pub fn create(&mut self, draft: CardDraft, actor: Actor, source: Option<Source>) -> Result<Card> {
        self.create_replacing(draft, actor, source, &[])
    }

    /// [`create`](Self::create), and the new card replaces the cards
    /// `replaces` (ids or unique prefixes): a `superseded` event each, in
    /// the same transaction. Replaced cards drop out of search; `show`
    /// still prints them, pointing at the new one. This is how several
    /// cards on one decision become one.
    pub fn create_replacing(
        &mut self,
        draft: CardDraft,
        actor: Actor,
        source: Option<Source>,
        replaces: &[String],
    ) -> Result<Card> {
        let draft = draft.validate()?;
        let class = draft.class.unwrap_or(Class::Context);
        let status = if class == Class::Axiom && actor == Actor::Agent { Status::Proposed } else { Status::Active };
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut old = Vec::new();
        for r in replaces {
            let Some(c) = card::get(&tx, r)? else { bail!("--replaces {r}: no such card") };
            if let Some(by) = &c.replaced_by {
                bail!("--replaces {r}: {} was already replaced by {by}", c.id);
            }
            if !old.contains(&c.id) {
                old.push(c.id);
            }
        }
        let id = card::new_id(&tx, &draft)?;
        let created = card::Created { class, status, draft };
        let event = insert_event(
            &tx,
            NewEvent {
                actor,
                card: Some(id.clone()),
                kind: "created".into(),
                payload: serde_json::to_value(&created)?,
                source,
            },
        )?;
        card::index(&tx, &id, &created, event.seq)?;
        for o in &old {
            insert_event(
                &tx,
                NewEvent {
                    actor,
                    card: Some(o.clone()),
                    kind: "superseded".into(),
                    payload: serde_json::to_value(card::Superseded { by: id.clone() })?,
                    source: None,
                },
            )?;
            tx.execute("UPDATE card SET replaced_by = ?1 WHERE id = ?2", params![id, o])?;
        }
        tx.commit()?;
        Ok(card::from_created(id, created, &event))
    }

    /// Like [`create`](Self::create), but first fits the keys to the
    /// vocabulary with `e`: a key that is an existing one in other words
    /// becomes that key (returned as [`Snap`]s); one that may be a synonym
    /// is refused unless listed in `new_keys`.
    pub fn remember(
        &mut self,
        draft: CardDraft,
        actor: Actor,
        source: Option<Source>,
        e: &dyn embed::Embedder,
        new_keys: &[String],
        replaces: &[String],
    ) -> Result<(Card, Vec<Snap>)> {
        let draft = draft.validate()?;
        let mut leaving = Vec::new();
        for r in replaces {
            if let Some(c) = self.card(r)? {
                leaving.push(c.id);
            }
        }
        let (draft, snaps) = recall::snap(&mut self.conn, draft, e, new_keys, &leaving)?;
        Ok((self.create_replacing(draft, actor, source, replaces)?, snaps))
    }

    /// Adds keys to an existing card (a `keyed` event), fitted to the
    /// vocabulary as in [`remember`](Self::remember). Typically a wording
    /// that missed the card, so the next search finds it at once. Returns
    /// the card and the keys actually added (keys it already has are
    /// skipped).
    pub fn add_keys(
        &mut self,
        id: &str,
        keys: &[String],
        actor: Actor,
        source: Option<Source>,
        e: &dyn embed::Embedder,
        new_keys: &[String],
    ) -> Result<(Card, Vec<String>, Vec<Snap>)> {
        let Some(card) = self.card(id)? else { bail!("no card {id}") };
        let mut problems = Vec::new();
        let keys = card::check_keys(keys, &mut problems);
        if keys.is_empty() {
            problems.push("no keys given".to_owned());
        }
        if !problems.is_empty() {
            bail!("can't add these keys:\n- {}", problems.join("\n- "));
        }
        let (keys, snaps) = recall::snap_keys(&mut self.conn, keys, e, new_keys, &[])?;
        let added: Vec<String> = keys.into_iter().filter(|k| !card.keys.contains(k)).collect();
        if added.is_empty() {
            return Ok((card, added, snaps));
        }
        if card.keys.len() + added.len() > MAX_KEYS_TOTAL {
            bail!(
                "{} has {} keys; {} more would pass {MAX_KEYS_TOTAL}: it covers too much, replace it with narrower cards",
                card.id,
                card.keys.len(),
                added.len()
            );
        }
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        insert_event(
            &tx,
            NewEvent {
                actor,
                card: Some(card.id.clone()),
                kind: "keyed".into(),
                payload: serde_json::to_value(card::Keyed { keys: added.clone() })?,
                source,
            },
        )?;
        card::tag(&tx, &card.id, &added)?;
        tx.commit()?;
        let card = self.card(&card.id)?.context("card vanished")?;
        Ok((card, added, snaps))
    }

    /// Cards whose keys are near any of `phrases` (by `e`), best first:
    /// most phrases matched, then closest key, then axioms, then newest.
    pub fn recall(&mut self, phrases: &[String], e: &dyn embed::Embedder) -> Result<Vec<Hit>> {
        recall::recall(&mut self.conn, phrases, e)
    }

    /// The card with this id, or the only one starting with it.
    pub fn card(&self, id: &str) -> Result<Option<Card>> {
        card::get(&self.conn, id)
    }

    /// Cards tagged with any of `keys` (normalised first), best first: most
    /// keys matched, then axioms, then context, then one-offs, newest first.
    pub fn find(&self, keys: &[String]) -> Result<Vec<Card>> {
        card::find(&self.conn, keys)
    }

    /// Logs a search for later analysis (misses, wordings that needed a
    /// second try, cards nobody finds). `hits` in the order shown.
    pub fn log_search(
        &mut self,
        op: &str,
        phrases: &[String],
        hits: &[SearchHit],
        session: Option<&str>,
        guide: Option<&str>,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO search (ts, op, phrases, hits, session, guide) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![now_ms(), op, serde_json::to_string(phrases)?, serde_json::to_string(hits)?, session, guide],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Logged searches with `seq > after`, oldest first.
    pub fn searches(&self, after: i64) -> Result<Vec<Search>> {
        let mut stmt = self
            .conn
            .prepare("SELECT seq, ts, op, phrases, hits, session, guide FROM search WHERE seq > ?1 ORDER BY seq")?;
        let rows = stmt.query_map([after], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (seq, ts, op, phrases, hits, session, guide) = row?;
            out.push(Search {
                seq,
                ts,
                op,
                phrases: serde_json::from_str(&phrases)?,
                hits: serde_json::from_str(&hits)?,
                session,
                guide,
            });
        }
        Ok(out)
    }

    /// The current cards for this board item (`--from`): each card created
    /// from it, or the card that replaced it (following replacements).
    pub fn cards_from(&self, board: &str, item: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT card FROM event WHERE kind = 'created' AND card IS NOT NULL
             AND json_extract(source, '$.board') = ?1 AND json_extract(source, '$.item') = ?2 ORDER BY seq",
        )?;
        let ids: Vec<String> = stmt.query_map(params![board, item], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        let mut heads = Vec::new();
        for mut id in ids {
            // A replacement chain is short, and cycles can't form (a card
            // only replaces older ones); the bound is a guard anyway.
            for _ in 0..64 {
                let next: Option<String> =
                    self.conn.query_row("SELECT replaced_by FROM card WHERE id = ?1", [&id], |r| r.get(0))?;
                match next {
                    Some(n) => id = n,
                    None => break,
                }
            }
            if !heads.contains(&id) {
                heads.push(id);
            }
        }
        Ok(heads)
    }

    /// The key vocabulary with how many cards use each, most used first.
    pub fn keys(&self) -> Result<Vec<(String, usize)>> {
        card::keys(&self.conn)
    }

    /// Events with `seq > after`, oldest first.
    pub fn events(&self, after: i64) -> Result<Vec<Event>> {
        let mut stmt = self
            .conn
            .prepare("SELECT seq, ts, actor, card, kind, payload, source FROM event WHERE seq > ?1 ORDER BY seq")?;
        let rows = stmt.query_map([after], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
            ))
        })?;
        let mut events = Vec::new();
        for row in rows {
            let (seq, ts, actor, card, kind, payload, source) = row?;
            events.push(Event {
                seq,
                ts,
                actor: Actor::parse(&actor)?,
                card,
                kind,
                payload: serde_json::from_str(&payload).with_context(|| format!("event {seq}: payload"))?,
                source: source
                    .map(|s| serde_json::from_str(&s))
                    .transpose()
                    .with_context(|| format!("event {seq}: source"))?,
            });
        }
        Ok(events)
    }

    /// The newest event's `seq`, 0 when empty.
    pub fn last_seq(&self) -> Result<i64> {
        let seq: Option<i64> = self.conn.query_row("SELECT max(seq) FROM event", [], |r| r.get(0)).optional()?.flatten();
        Ok(seq.unwrap_or(0))
    }
}

fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn insert_event(tx: &rusqlite::Transaction, e: NewEvent) -> Result<Event> {
    let ts = now_ms();
    let payload = serde_json::to_string(&e.payload)?;
    let source = e.source.as_ref().map(serde_json::to_string).transpose()?;
    tx.execute(
        "INSERT INTO event (ts, actor, card, kind, payload, source) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![ts, e.actor.as_str(), e.card, e.kind, payload, source],
    )?;
    let seq = tx.last_insert_rowid();
    Ok(Event { seq, ts, actor: e.actor, card: e.card, kind: e.kind, payload: e.payload, source: e.source })
}

/// WAL is stored in the file, so only a new database needs switching. That
/// takes an exclusive lock, and SQLite reports BUSY for it without waiting
/// on the busy handler, so retry when several connections open a new
/// database at once.
fn set_wal(conn: &Connection) -> Result<()> {
    let deadline = std::time::Instant::now() + BUSY_TIMEOUT;
    loop {
        match conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0)) {
            Ok(mode) if mode.eq_ignore_ascii_case("wal") => return Ok(()),
            Ok(mode) => bail!("journal mode stays {mode}"),
            Err(e) if is_busy(&e) && std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

fn is_busy(e: &rusqlite::Error) -> bool {
    matches!(e.sqlite_error_code(), Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked))
}

/// `$XDG_STATE_HOME/todai/memory` (else `~/.local/state/todai/memory`).
pub fn dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("todai").join("memory"))
}

/// The database for the project rooted at `root` (an absolute path):
/// `NAME-HASH.sqlite` in [`dir`], NAME being the folder's name (readable)
/// and HASH a hash of the whole path (two `api` folders don't collide).
/// Moving the project means a new, empty memory.
pub fn path_for(root: &Path) -> Option<PathBuf> {
    Some(dir()?.join(file_name(root)))
}

fn file_name(root: &Path) -> String {
    let name: String = root
        .file_name()
        .map(|n| n.to_string_lossy().chars().map(|c| if c.is_alphanumeric() || "-_.".contains(c) { c } else { '_' }).collect())
        .filter(|n: &String| !n.is_empty())
        .unwrap_or_else(|| "root".into());
    format!("{name}-{:016x}.sqlite", fnv1a(root.as_os_str().as_encoded_bytes()))
}

/// FNV-1a, 64 bit: stable across Rust versions, unlike `DefaultHasher`.
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}
