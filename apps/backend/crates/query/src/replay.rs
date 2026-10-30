//! Recordings, read to be understood rather than played.
//!
//! The player reads a recording through the server's replay routes, frame by
//! frame. The AI's session reader needs something else: which of a set of
//! sessions were recorded, and the frames that say what a person did in one of
//! them. Mouse and touch tracks, scrolls and anything over [`MAX_FRAME_BYTES`]
//! are left in ClickHouse: they draw a cursor and carry no fact a sentence
//! needs, and they are most of a recording's rows.

use chrono::{DateTime, Utc};
use clickhouse::Row;
use micaforge_core::Result;
use micaforge_store::Ch;
use serde::Deserialize;

use crate::exec::fetch_all;
use crate::sql::{fmt_ts, Param};

/// Largest frame read, in bytes of JSON.
///
/// A full snapshot of an ordinary page is tens to hundreds of kilobytes. One
/// past this is a page that inlined its images or fonts, and reading it would
/// cost memory for markup no label is taken from.
pub const MAX_FRAME_BYTES: u32 = 4 * 1024 * 1024;

/// One stored rrweb frame.
#[derive(Debug, Clone, Row, Deserialize)]
pub struct Frame {
    /// When, epoch milliseconds.
    pub t: i64,
    /// The rrweb event type.
    pub kind: u8,
    /// The rrweb payload, as stored.
    pub data: String,
}

/// The sessions in `ids` that have a recording between `from` and `to`.
pub async fn recorded_among(
    ch: &Ch,
    site: u16,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    ids: &[String],
) -> Result<Vec<String>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    #[derive(Debug, Row, Deserialize)]
    struct Id {
        session_id: String,
    }
    let rows = fetch_all::<Id>(
        ch,
        "replay_recorded_among",
        "SELECT DISTINCT session_id FROM replay_events \
         WHERE site_id = ? \
           AND timestamp >= toDateTime64(?, 3, 'UTC') AND timestamp < toDateTime64(?, 3, 'UTC') \
           AND has(splitByChar(',', ?), session_id)",
        &[
            Param::U16(site),
            Param::Str(fmt_ts(from)),
            Param::Str(fmt_ts(to)),
            Param::Str(ids.join(",")),
        ],
    )
    .await?;
    Ok(rows.into_iter().map(|r| r.session_id).collect())
}

/// The frames of one recording that say what happened, oldest first, at most
/// `limit` of them.
///
/// Kept: full snapshots (2) and meta (4), which name the page and its
/// elements, and the incremental sources that are a person's acts or the
/// page's answers to them: mutations (0), clicks and focus (2), viewport
/// changes (4) and input (5). Read by the replay table's own sort key, so this
/// touches only that session's granules.
pub async fn reading_frames(ch: &Ch, site: u16, session: &str, limit: u32) -> Result<Vec<Frame>> {
    let sql = format!(
        "SELECT toUnixTimestamp64Milli(timestamp) AS t, `type` AS kind, data \
         FROM replay_events \
         WHERE site_id = ? AND session_id = ? \
           AND length(data) <= {MAX_FRAME_BYTES} \
           AND (`type` IN (2, 4) \
                OR (`type` = 3 AND JSONExtractUInt(data, 'source') IN (0, 2, 4, 5))) \
         ORDER BY timestamp ASC, seq ASC \
         LIMIT {limit}",
        limit = limit.max(1),
    );
    fetch_all::<Frame>(
        ch,
        "replay_reading_frames",
        &sql,
        &[Param::U16(site), Param::Str(session.to_string())],
    )
    .await
}
