//! Copies: what people copy from the site, and from where.
//!
//! The rows are `events` of kind `copy`, written by the tracker's copy plugin:
//! `event_name` is `code` (from a code block) or `text`, and `props` holds the
//! `section` (the text of the nearest heading above), the code block's `lang`
//! when its markup names one, and `chars`, the length copied. The copied text
//! itself is never sent, so it is not here.
//!
//! Two readings, one per question on the screen: which pages are copied from
//! (with their pageviews, so a page copied from ten times in a hundred views
//! ranks apart from one copied ten times in a million), and which blocks on
//! them: a section and a kind, with the language of the code.

use clickhouse::Row;
use micaforge_core::{QueryEnvelope, Result, Table};
use micaforge_store::Ch;
use serde::{Deserialize, Serialize};

use crate::exec::fetch_all;
use crate::sql::scope_predicate;

/// Most pages and blocks listed.
const MAX_ROWS: u32 = 200;

/// The props document as text, for `JSONExtract*`.
const PROPS: &str = "toJSONString(props)";

/// One page people copied from.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CopiedPage {
    /// The path.
    pub pathname: String,
    /// Copies of any kind.
    pub copies: u64,
    /// Copies from code blocks.
    pub code: u64,
    /// Distinct visitors who copied.
    pub visitors: u64,
    /// Pageviews of the page in the window, for scale.
    pub pageviews: u64,
}

/// One block people copied: a section of a page, and what kind of text.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CopiedBlock {
    /// The page it is on.
    pub pathname: String,
    /// The nearest heading above it; empty above the first heading.
    pub section: String,
    /// `code` | `text`.
    pub kind: String,
    /// The code block's language; empty when its markup names none.
    pub lang: String,
    /// How many times it was copied.
    pub copies: u64,
    /// Distinct visitors who copied it.
    pub visitors: u64,
    /// The median length copied, in characters; 0 when not known.
    pub median_chars: u64,
}

/// The whole report.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Copies {
    /// Copies over the window.
    pub copies: u64,
    /// Of them, from code blocks.
    pub code: u64,
    /// Distinct visitors who copied anything.
    pub visitors: u64,
    /// Pages, most copied from first.
    pub pages: Vec<CopiedPage>,
    /// Blocks, most copied first.
    pub blocks: Vec<CopiedBlock>,
}

#[derive(Debug, Row, Deserialize)]
struct TotalsRaw {
    copies: u64,
    code: u64,
    visitors: u64,
}

#[derive(Debug, Row, Deserialize)]
struct PageRaw {
    pathname: String,
    copies: u64,
    code: u64,
    visitors: u64,
    pageviews: u64,
}

#[derive(Debug, Row, Deserialize)]
struct BlockRaw {
    pathname: String,
    section: String,
    kind: String,
    lang: String,
    copies: u64,
    visitors: u64,
    median_chars: u64,
}

/// `GET /api/stats/copies`.
pub async fn copies(ch: &Ch, env: &QueryEnvelope) -> Result<Copies> {
    let (scope, params) = scope_predicate(env, Table::Events)?;
    let copy = "kind = 'copy'";

    let totals = fetch_all::<TotalsRaw>(
        ch,
        "copies_totals",
        &format!(
            "SELECT
  toUInt64(count()) AS n,
  toUInt64(countIf(event_name = 'code')) AS c,
  uniq(visitor_id) AS v
FROM events
WHERE {scope} AND {copy}"
        ),
        &params,
    )
    .await?
    .into_iter()
    .next();

    // Pageviews are read in the same scan, for the pages that have a copy.
    let pages = fetch_all::<PageRaw>(
        ch,
        "copies_pages",
        &format!(
            "SELECT pathname,
  toUInt64(countIf({copy})) AS n,
  toUInt64(countIf({copy} AND event_name = 'code')) AS c,
  uniqIf(visitor_id, {copy}) AS v,
  toUInt64(countIf(kind = 'pageview')) AS pv
FROM events
WHERE {scope} AND kind IN ('copy', 'pageview')
GROUP BY pathname
HAVING n > 0
ORDER BY n DESC, pathname ASC
LIMIT {MAX_ROWS}"
        ),
        &params,
    )
    .await?;

    let blocks = fetch_all::<BlockRaw>(
        ch,
        "copies_blocks",
        &format!(
            "SELECT pathname,
  JSONExtractString({PROPS}, 'section') AS sec,
  event_name AS k,
  JSONExtractString({PROPS}, 'lang') AS lg,
  toUInt64(count()) AS n,
  uniq(visitor_id) AS v,
  toUInt64(round(ifNotFinite(medianIf(JSONExtractUInt({PROPS}, 'chars'),
    JSONExtractUInt({PROPS}, 'chars') > 0), 0))) AS ch
FROM events
WHERE {scope} AND {copy}
GROUP BY pathname, sec, k, lg
ORDER BY n DESC, pathname ASC, sec ASC, k ASC, lg ASC
LIMIT {MAX_ROWS}"
        ),
        &params,
    )
    .await?;

    let totals = totals.unwrap_or(TotalsRaw {
        copies: 0,
        code: 0,
        visitors: 0,
    });
    Ok(Copies {
        copies: totals.copies,
        code: totals.code,
        visitors: totals.visitors,
        pages: pages
            .into_iter()
            .map(|p| CopiedPage {
                pathname: p.pathname,
                copies: p.copies,
                code: p.code,
                visitors: p.visitors,
                pageviews: p.pageviews,
            })
            .collect(),
        blocks: blocks.into_iter().map(block).collect(),
    })
}

/// A stored row as the report shows it. `event_name` is the plugin's word,
/// and anything else a hand-made hit carried reads as text.
fn block(b: BlockRaw) -> CopiedBlock {
    CopiedBlock {
        kind: if b.kind == "code" { "code" } else { "text" }.to_string(),
        pathname: b.pathname,
        section: b.section,
        lang: b.lang,
        copies: b.copies,
        visitors: b.visitors,
        median_chars: b.median_chars,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(kind: &str) -> BlockRaw {
        BlockRaw {
            pathname: "/docs".into(),
            section: "Install".into(),
            kind: kind.into(),
            lang: "bash".into(),
            copies: 3,
            visitors: 2,
            median_chars: 20,
        }
    }

    #[test]
    fn a_block_is_code_or_text_and_nothing_else() {
        assert_eq!(block(raw("code")).kind, "code");
        assert_eq!(block(raw("text")).kind, "text");
        assert_eq!(block(raw("<script>")).kind, "text");
        let b = block(raw("code"));
        assert_eq!(
            (
                b.section.as_str(),
                b.lang.as_str(),
                b.copies,
                b.median_chars
            ),
            ("Install", "bash", 3, 20)
        );
    }

    #[test]
    fn an_empty_report_serialises_with_every_field() {
        let v = serde_json::to_value(Copies::default()).unwrap();
        for key in ["copies", "code", "visitors", "pages", "blocks"] {
            assert!(v.get(key).is_some(), "{key}");
        }
    }
}
