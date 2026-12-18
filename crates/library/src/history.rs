//! History: sessions and plays (docs/library.md, History).

use crate::error::{invalid, not_found, Result};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{check_uid, ms_to_rfc3339, new_uid, now_ms, parse_rfc3339};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;

/// A play counts at 30 s of audible time, or when the deck reached the track's end.
const COUNTED_MS: u64 = 30_000;
/// A gap without plays this long ends a session.
const SESSION_GAP_MS: i64 = 2 * 3600 * 1000;

/// `history_sessions` input: newest first, `before` a session uid to page past.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionsQuery {
    pub limit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// One entry of `history_sessions`; `plays` counts counted plays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistorySessionSummary {
    pub uid: String,
    pub name: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub plays: u64,
}

/// `history_sessions` output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SessionsOut {
    pub sessions: Vec<HistorySessionSummary>,
}

/// `history_record_play` input. The app shell reports a deck's play of a track whenever the deck
/// stops it (`ended: false`, `played_ms` so far) and when it ejects it (`ended: true`). Reports
/// with the same track, deck and `started_at` update one play. `reached_end` says the deck
/// played up to the end of the track; such a play counts whatever its `played_ms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordPlay {
    pub track: String,
    pub deck: u8,
    pub started_at: String,
    pub played_ms: u64,
    pub ended: bool,
    #[serde(default)]
    pub reached_end: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit_list: Option<String>,
}

/// `history_record_play` output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecordPlayResult {
    pub play: String,
    pub counted: bool,
}

/// `history_rename` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rename {
    pub uid: String,
    pub name: String,
}

/// The open session and the end of its last play.
fn open_session(tx: &Tx) -> Result<Option<(String, i64)>> {
    Ok(tx
        .conn()
        .query_row(
            "SELECT s.uid, max(s.started_at, coalesce((SELECT max(p.started_at + p.played_ms) FROM history_plays p WHERE p.session = s.uid), 0))
             FROM history_sessions s WHERE s.ended_at IS NULL ORDER BY s.started_at DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

/// The session a play at `at` belongs to: this run's open session within the gap, else none.
fn current_session(tx: &Tx, at: i64) -> Result<Option<String>> {
    let opened_this_run = tx.library().inner_session_opened().load(Ordering::Acquire);
    Ok(match open_session(tx)? {
        Some((uid, last)) if opened_this_run && at - last <= SESSION_GAP_MS => Some(uid),
        _ => None,
    })
}

/// The session for a counted play: the current one, or a new one after closing a stale one.
fn session_for_counted(tx: &Tx, at: i64) -> Result<String> {
    if let Some(uid) = current_session(tx, at)? {
        return Ok(uid);
    }
    if let Some((stale, last)) = open_session(tx)? {
        tx.conn().execute("UPDATE history_sessions SET ended_at = ?2 WHERE uid = ?1", params![stale, last])?;
    }
    let uid = new_uid();
    tx.conn().execute("INSERT INTO history_sessions (uid, name, started_at) VALUES (?1, '', ?2)", params![uid, at])?;
    tx.library().inner_session_opened().store(true, Ordering::Release);
    Ok(uid)
}

impl Tx<'_> {
    pub fn history_record_play(&self, input: &RecordPlay) -> Result<RecordPlayResult> {
        self.require_write()?;
        let track = self.resolve(&input.track)?;
        if !(1..=4).contains(&input.deck) {
            return invalid("deck is 1-4");
        }
        if let Some(e) = &input.edit_list {
            check_uid(e, "edit list")?;
        }
        let started = parse_rfc3339(&input.started_at, "started_at")?;
        let existing: Option<(String, bool, bool, Option<String>)> = self
            .conn()
            .query_row(
                "SELECT uid, counted, closed, session FROM history_plays WHERE track = ?1 AND deck = ?2 AND started_at = ?3",
                params![track, input.deck, started],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let counted = input.played_ms >= COUNTED_MS || input.reached_end;
        let (play, was_counted, session) = match existing {
            Some((_, _, true, _)) => return invalid("that play already ended"),
            Some((uid, was_counted, false, session)) => (uid, was_counted, session),
            None => (new_uid(), false, None),
        };
        let counted = counted || was_counted;
        let session = match (session, counted) {
            (Some(s), _) => Some(s),
            (None, true) => Some(session_for_counted(self, started)?),
            (None, false) => current_session(self, started)?,
        };
        self.conn().execute(
            "INSERT INTO history_plays (uid, session, track, deck, started_at, played_ms, counted, closed, edit_list) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (uid) DO UPDATE SET session = excluded.session, played_ms = excluded.played_ms, counted = excluded.counted,
                closed = excluded.closed, edit_list = coalesce(excluded.edit_list, edit_list)",
            params![play, session, track, input.deck, started, input.played_ms as i64, counted, input.ended, input.edit_list],
        )?;
        if counted && !was_counted {
            self.conn().execute(
                "UPDATE tracks SET play_count = play_count + 1, last_played_at = max(coalesce(last_played_at, 0), ?2) WHERE uid = ?1",
                params![track, started],
            )?;
            self.touch_track(&track)?;
        }
        self.area(Area::History);
        Ok(RecordPlayResult { play, counted })
    }

    pub fn history_end_session(&self) -> Result<Empty> {
        self.require_write()?;
        if let Some((uid, _)) = open_session(self)? {
            self.conn().execute("UPDATE history_sessions SET ended_at = ?2 WHERE uid = ?1", params![uid, now_ms()])?;
            self.area(Area::History);
        }
        self.library().inner_session_opened().store(false, Ordering::Release);
        Ok(Empty {})
    }

    pub fn history_sessions(&self, input: &SessionsQuery) -> Result<SessionsOut> {
        if !(1..=500).contains(&input.limit) {
            return invalid("limit is 1-500");
        }
        let before: i64 = match &input.before {
            Some(uid) => self
                .conn()
                .query_row("SELECT started_at FROM history_sessions WHERE uid = ?1", [uid], |r| r.get(0))
                .optional()?
                .map_or_else(|| not_found(format!("no history session {uid}")), Ok)?,
            None => i64::MAX,
        };
        let mut stmt = self.conn().prepare_cached(
            "SELECT uid, name, started_at, ended_at, (SELECT count(*) FROM history_plays p WHERE p.session = s.uid AND p.counted = 1)
             FROM history_sessions s WHERE started_at < ?1 ORDER BY started_at DESC, uid DESC LIMIT ?2",
        )?;
        let sessions = stmt
            .query_map(params![before, input.limit], |r| {
                Ok(HistorySessionSummary {
                    uid: r.get(0)?,
                    name: r.get(1)?,
                    started_at: ms_to_rfc3339(r.get(2)?),
                    ended_at: r.get::<_, Option<i64>>(3)?.map(ms_to_rfc3339),
                    plays: r.get::<_, i64>(4)? as u64,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(SessionsOut { sessions })
    }

    pub fn history_get(&self, input: &UidArg) -> Result<HistorySession> {
        let row: Option<(String, i64, Option<i64>)> = self
            .conn()
            .query_row("SELECT name, started_at, ended_at FROM history_sessions WHERE uid = ?1", [&input.uid], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?;
        let Some((name, started, ended)) = row else { return not_found(format!("no history session {}", input.uid)) };
        let mut stmt = self.conn().prepare_cached(
            "SELECT uid, track, deck, started_at, played_ms, counted, edit_list FROM history_plays WHERE session = ?1 ORDER BY started_at, uid",
        )?;
        let plays = stmt
            .query_map([&input.uid], |r| {
                Ok(Play {
                    uid: r.get(0)?,
                    track: r.get(1)?,
                    deck: r.get(2)?,
                    started_at: ms_to_rfc3339(r.get(3)?),
                    played_ms: r.get::<_, i64>(4)? as u64,
                    counted: r.get(5)?,
                    edit_list: r.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(HistorySession { uid: input.uid.clone(), name, started_at: ms_to_rfc3339(started), ended_at: ended.map(ms_to_rfc3339), plays })
    }

    pub fn history_rename(&self, input: &Rename) -> Result<Empty> {
        self.require_write()?;
        if input.name.chars().count() > 128 {
            return invalid("session names are at most 128 characters");
        }
        if self.conn().execute("UPDATE history_sessions SET name = ?2 WHERE uid = ?1", params![input.uid, input.name])? == 0 {
            return not_found(format!("no history session {}", input.uid));
        }
        self.area(Area::History);
        Ok(Empty {})
    }

    pub fn history_delete(&self, input: &UidArg) -> Result<Empty> {
        self.require_write()?;
        if self.conn().execute("DELETE FROM history_sessions WHERE uid = ?1", [&input.uid])? == 0 {
            return not_found(format!("no history session {}", input.uid));
        }
        self.area(Area::History);
        Ok(Empty {})
    }
}
