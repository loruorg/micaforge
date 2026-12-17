//! Deciding what sent the request.
//!
//! Three answers, and the difference between them is the difference between the
//! three tables in `docs/CONTRACT.md` §1:
//!
//! - [`Classification::Agent`] — a client we can name. Goes to `agent_events`
//!   with an operator, a purpose and a verification result.
//! - [`Classification::SuspectedBot`] — not a person, not nameable. Goes to
//!   `bot_events` with the score and the reasons that produced it, so an
//!   operator can audit the judgement instead of trusting it.
//! - [`Classification::Human`] — everything else. Goes to `events`.
//!
//! The bar for `Human` is *not* proof of humanity, and the name of the third
//! variant is deliberately `SuspectedBot` rather than `Bot`. Heuristics on a
//! header set are evidence, not certainty, and a product whose first principle
//! is "never invent a number" does not get to dress a guess as a fact. What it
//! can do is show its working, which is what [`BotSignals`] is for.

use micaforge_core::Table;
use serde::Serialize;

use crate::catalog::{find_by_ua, AgentDef};

/// The score at or above which a hit is treated as non-human.
///
/// Set so that a single strong signal (a library user agent, a headless
/// browser token, an empty user agent plus one missing browser header) is
/// enough, while any one weak signal on its own is not. A real browser behind a
/// privacy extension strips headers, and misfiling those readers as bots is the
/// more expensive mistake: an under-counted human is a lie about the audience,
/// while an over-counted one is a lie about the traffic.
pub const BOT_THRESHOLD: u8 = 50;

/// What a request was, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Classification {
    /// A person in a browser, as far as the request can show.
    Human,
    /// A named non-human client from the catalog.
    Agent(&'static AgentDef),
    /// Non-human, but not nameable.
    SuspectedBot(BotSignals),
}

impl Classification {
    /// The ClickHouse table this hit is written to.
    ///
    /// The one place the three-way decision turns into storage, so that the
    /// ingest path never re-derives it and the two can never disagree.
    pub fn table(&self) -> Table {
        match self {
            Classification::Human => Table::Events,
            Classification::Agent(_) => Table::AgentEvents,
            Classification::SuspectedBot(_) => Table::BotEvents,
        }
    }

    /// True when this hit counts towards the human-audience numbers.
    pub fn is_human(&self) -> bool {
        matches!(self, Classification::Human)
    }

    /// The catalog entry, when the client was nameable.
    pub fn agent(&self) -> Option<&'static AgentDef> {
        match self {
            Classification::Agent(def) => Some(def),
            _ => None,
        }
    }

    /// The evidence, when the client was judged rather than named.
    pub fn signals(&self) -> Option<&BotSignals> {
        match self {
            Classification::SuspectedBot(signals) => Some(signals),
            _ => None,
        }
    }
}

/// Why a request was judged non-human, and how strongly.
///
/// Both fields are written to `bot_events` (`score UInt8`, `reasons String`).
/// Keeping the reasons is what makes the classifier reviewable: an operator who
/// disagrees with a judgement can see the exact rule that made it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct BotSignals {
    /// 0–100. Saturates rather than wraps.
    pub score: u8,
    /// One short phrase per rule that fired, in the order they were tested.
    pub reasons: Vec<String>,
    /// What kind of non-human client the strongest rule points to. The
    /// `class` column of `bot_events`.
    pub class: BotClass,
    /// The AI agent's slug, when the client signed its requests as one
    /// ([`AI_BROWSER_AGENTS`]). The `agent_id` column of `bot_events`.
    pub agent: Option<&'static str>,
}

/// The kind of non-human client, `docs/CONTRACT.md` §1.3.
///
/// `crawler`, `monitor` and `preview` are the declared, mostly welcome ones.
/// `tool`, `automation`, `spoof` and `suspect` are the ones that hide or
/// scrape. `ai_agent` is an AI model driving a real browser for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BotClass {
    /// Says it is a crawler, spider or bot.
    Crawler,
    /// An uptime or performance monitor.
    Monitor,
    /// A link preview or unfurl fetcher.
    Preview,
    /// An HTTP library or command-line tool.
    Tool,
    /// A browser under automation: headless, WebDriver, CDP.
    Automation,
    /// A named crawler's user agent inside a page that ran JavaScript, which
    /// no crawler does.
    Spoof,
    /// An AI model driving a browser, identified by a signed header.
    AiAgent,
    /// No declaration: the request only looked wrong.
    #[default]
    Suspect,
}

impl BotClass {
    /// The value as written to ClickHouse and to JSON.
    pub fn as_str(&self) -> &'static str {
        match self {
            BotClass::Crawler => "crawler",
            BotClass::Monitor => "monitor",
            BotClass::Preview => "preview",
            BotClass::Tool => "tool",
            BotClass::Automation => "automation",
            BotClass::Spoof => "spoof",
            BotClass::AiAgent => "ai_agent",
            BotClass::Suspect => "suspect",
        }
    }

    /// Every class, in the order a report lists them.
    pub fn all() -> &'static [BotClass] {
        &[
            BotClass::AiAgent,
            BotClass::Crawler,
            BotClass::Monitor,
            BotClass::Preview,
            BotClass::Tool,
            BotClass::Automation,
            BotClass::Spoof,
            BotClass::Suspect,
        ]
    }

    /// True for the classes that declare themselves.
    pub fn is_declared(&self) -> bool {
        matches!(
            self,
            BotClass::Crawler | BotClass::Monitor | BotClass::Preview
        )
    }
}

impl BotSignals {
    /// True when the score clears [`BOT_THRESHOLD`].
    pub fn is_bot(&self) -> bool {
        self.score >= BOT_THRESHOLD
    }

    /// The reasons as one comma-separated string, for the `reasons` column.
    pub fn reasons_joined(&self) -> String {
        self.reasons.join(",")
    }

    fn add(&mut self, weight: u8, reason: &str) {
        self.score = self.score.saturating_add(weight).min(100);
        self.reasons.push(reason.to_string());
    }

    /// Record a rule that also says what kind of client this is. The first
    /// class set wins, so rules are tested strongest first.
    fn add_class(&mut self, weight: u8, reason: &str, class: BotClass) {
        self.add(weight, reason);
        if self.class == BotClass::Suspect {
            self.class = class;
        }
    }
}

/// The request headers the classifier reads.
///
/// A borrowed view rather than a map: the ingest path already holds the header
/// map, and copying six strings per hit for the sake of a tidier signature is a
/// cost paid on every single request.
///
/// `signature_agent` is the `Signature-Agent` header from the Web Bot Auth
/// drafts, where a client cryptographically signs its own identity. Micaforge
/// does not verify the signature here — that needs the operator's key set — but
/// a client that *names itself* in a dedicated header is telling the truth about
/// what it is even when its user agent is a copied browser string, and that is
/// worth reading.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HeaderView<'a> {
    /// `Accept`.
    pub accept: Option<&'a str>,
    /// `Accept-Language`.
    pub accept_language: Option<&'a str>,
    /// `Sec-Fetch-Mode`.
    pub sec_fetch_mode: Option<&'a str>,
    /// `Sec-CH-UA`.
    pub sec_ch_ua: Option<&'a str>,
    /// `From`, the contact address a well-behaved crawler advertises.
    pub from: Option<&'a str>,
    /// `Signature-Agent`, the self-declared identity from Web Bot Auth.
    pub signature_agent: Option<&'a str>,
    /// The automation bitmask from the page (`a` in `docs/CONTRACT.md` §4,
    /// `automation` on the edge). Not a header, but evidence of the same kind:
    /// what the client showed about itself. 0 means nothing was seen.
    pub automation: u32,
    /// The source address is in a hosting or data-centre network. Weak on its
    /// own: VPNs, corporate proxies and privacy relays exit from those too.
    pub datacenter: bool,
    /// A page that ran the tracker reported no screen size. Set only on the
    /// browser beacon route, where every real page has one.
    pub no_screen: bool,
    /// A page that ran the tracker reported no time zone. Beacon route only.
    pub no_timezone: bool,
}

impl<'a> HeaderView<'a> {
    /// A view with nothing set, for a caller that has only a user agent.
    pub fn empty() -> Self {
        HeaderView::default()
    }
}

/// Library and tool tokens. Anything here is a program, not a browser.
const CLIENT_LIBRARIES: &[&str] = &[
    "curl/",
    "wget",
    "python-requests",
    "python-urllib",
    "aiohttp",
    "httpx",
    "go-http-client",
    "java/",
    "okhttp",
    "axios/",
    "node-fetch",
    "undici",
    "libwww-perl",
    "lwp::simple",
    "guzzlehttp",
    "php/",
    "ruby",
    "httpclient",
    "apache-httpclient",
    "postmanruntime",
    "insomnia",
    "restsharp",
    "scrapy",
    "http_request2",
    "winhttp",
    "zgrab",
    "go-resty",
    "colly",
    "reqwest",
    "hackney",
    "mechanize",
    "httrack",
    "nutch",
    "masscan",
    "nmap",
    "nikto",
    "sqlmap",
    "wpscan",
    "python/",
    "dart:io",
    "java-http-client",
    "headless-shell",
];

/// Automation tokens. A real reader may be behind one, but the session is
/// driven by a script.
const HEADLESS_TOKENS: &[&str] = &[
    "headlesschrome",
    "headless",
    "phantomjs",
    "puppeteer",
    "playwright",
    "selenium",
    "webdriver",
    "electron/",
    "chrome-lighthouse",
    "cypress",
    "prerender",
];

/// The automation bits and their reason names, `docs/CONTRACT.md` §4. Each
/// is proof on its own.
const AUTOMATION_BITS: &[(u32, &str)] = &[
    (1, "webdriver"),
    (2, "cdp"),
    (4, "selenium"),
    (8, "headless_brand"),
    (16, "site"),
];

/// Weak page signals in the same bitmask. Each needs a second signal.
const WEAK_PAGE_BITS: &[(u32, &str)] = &[(32, "zero_window")];

/// Uptime and performance monitors. Checked before the generic tokens, so a
/// monitor is not filed as a crawler.
const MONITOR_TOKENS: &[&str] = &[
    "uptime",
    "pingdom",
    "statuscake",
    "site24x7",
    "freshping",
    "newrelicpinger",
    "datadog",
    "checkly",
    "hetrixtools",
    "gtmetrix",
    "pagespeed",
    "lighthouse",
    "monitor",
];

/// Link preview and unfurl fetchers that a catalog entry does not name.
const PREVIEW_TOKENS: &[&str] = &[
    "whatsapp",
    "telegrambot",
    "slackbot",
    "slack-imgproxy",
    "discordbot",
    "skypeuripreview",
    "redditbot",
    "embedly",
    "iframely",
    "vkshare",
    "pinterestbot",
    "linkedinbot",
    "mastodon",
    "preview",
];

/// Real browsers whose name contains a generic bot token.
const BOT_TOKEN_FALSE_POSITIVES: &[&str] = &["cubot"];

/// AI agents that drive a real browser and sign their requests with Web Bot
/// Auth. `(Signature-Agent value, slug)`. The header value is the operator's
/// origin, quoted as a structured-field string.
pub const AI_BROWSER_AGENTS: &[(&str, &str)] = &[("https://chatgpt.com", "chatgpt-agent")];

/// Generic self-descriptions. Weaker evidence than the two lists above, because
/// a handful of real products carry them, but strong enough to matter.
const GENERIC_BOT_TOKENS: &[&str] = &[
    "bot",
    "crawler",
    "spider",
    "scraper",
    "crawl",
    "fetcher",
    "indexer",
    "archiver",
    "monitor",
    "checker",
    "validator",
    "preview",
    "feed",
];

/// Classify one request.
///
/// Order matters and is not negotiable:
///
/// 1. A self-declared identity (`Signature-Agent`) that names a catalog entry.
/// 2. A catalog product token in the user agent.
/// 3. Heuristics.
///
/// Naming beats scoring every time. An agent that fetches with a copied browser
/// user agent but declares itself in a signed header is a named agent, and a
/// crawler whose token we know is never sent down the heuristic path where it
/// could be scored as merely suspicious.
///
/// `ip` is accepted and not yet read: proving a source address belongs to the
/// operator it claims needs the fetched range set in [`crate::verify`], which
/// this function does not own and must not block on. The parameter is in the
/// signature so that adding that step later is not an API break for every
/// caller.
pub fn classify(user_agent: &str, headers: &HeaderView<'_>, ip: Option<&str>) -> Classification {
    let _ = ip;

    if let Some(declared) = headers.signature_agent {
        if let Some(def) = find_by_ua(declared) {
            return Classification::Agent(def);
        }
        if let Some(slug) = ai_browser_agent(declared) {
            return Classification::SuspectedBot(BotSignals {
                score: 100,
                reasons: vec![format!("ai_agent:{slug}")],
                class: BotClass::AiAgent,
                agent: Some(slug),
            });
        }
    }

    if let Some(def) = find_by_ua(user_agent) {
        return Classification::Agent(def);
    }

    let signals = score(user_agent, headers);
    if signals.is_bot() {
        Classification::SuspectedBot(signals)
    } else {
        Classification::Human
    }
}

/// The AI browser agent a `Signature-Agent` value names, if any.
///
/// The header is a structured-field string, so the value may arrive quoted.
pub fn ai_browser_agent(declared: &str) -> Option<&'static str> {
    let value = declared.trim().trim_matches('"').trim_end_matches('/');
    AI_BROWSER_AGENTS
        .iter()
        .find(|(origin, _)| value.eq_ignore_ascii_case(origin))
        .map(|(_, slug)| *slug)
}

/// Score a request without deciding on it.
///
/// Exposed so the ingest path can record the evidence for a hit that was *not*
/// filed as a bot, and so the rules can be exercised directly from a test.
pub fn score(user_agent: &str, headers: &HeaderView<'_>) -> BotSignals {
    let mut signals = BotSignals::default();
    let ua = user_agent.trim();
    let lower = ua.to_ascii_lowercase();

    // The page saw a driver. As strong as a headless token, and true however
    // real the headers look: a headed Chrome under automation sends them all.
    for (bit, name) in AUTOMATION_BITS {
        if headers.automation & bit != 0 {
            signals.add_class(60, &format!("automation:{name}"), BotClass::Automation);
        }
    }

    if ua.is_empty() {
        // Every browser sends one. Its absence is the loudest single signal
        // short of a self-declared library.
        signals.add_class(60, "empty_user_agent", BotClass::Tool);
    } else {
        if let Some(token) = HEADLESS_TOKENS.iter().find(|t| lower.contains(**t)) {
            signals.add_class(
                60,
                &format!("headless:{}", token.trim_end_matches('/')),
                BotClass::Automation,
            );
        }
        if let Some(token) = CLIENT_LIBRARIES.iter().find(|t| lower.contains(**t)) {
            signals.add_class(
                60,
                &format!("http_library:{}", token.trim_end_matches('/')),
                BotClass::Tool,
            );
        }
        // A real browser named like a bot (`Cubot` phones) loses the word
        // before the token search runs.
        let mut words = lower.clone();
        for fp in BOT_TOKEN_FALSE_POSITIVES {
            words = words.replace(fp, "");
        }
        if let Some(token) = MONITOR_TOKENS.iter().find(|t| words.contains(**t)) {
            signals.add_class(50, &format!("monitor:{token}"), BotClass::Monitor);
        } else if let Some(token) = PREVIEW_TOKENS.iter().find(|t| words.contains(**t)) {
            signals.add_class(50, &format!("preview:{token}"), BotClass::Preview);
        } else if let Some(token) = GENERIC_BOT_TOKENS.iter().find(|t| words.contains(**t)) {
            signals.add_class(50, &format!("self_described:{token}"), BotClass::Crawler);
        }
        // Well-behaved crawlers advertise a contact URL inside the user agent,
        // usually as `+https://…`. Browsers never do.
        if lower.contains("+http") || lower.contains("(+") {
            signals.add(30, "contact_url_in_user_agent");
        }
        if ua.len() < 20 {
            signals.add(25, "user_agent_too_short");
        }
        if !lower.contains("mozilla") && !lower.contains('(') {
            // Not proof of anything on its own, but a browser string always
            // carries a platform in parentheses.
            signals.add(20, "no_platform_comment");
        }
    }

    for (bit, name) in WEAK_PAGE_BITS {
        if headers.automation & bit != 0 {
            signals.add(30, &format!("page:{name}"));
        }
    }
    if headers.no_screen {
        // Every real page has a screen. Headless runs often report 0x0.
        signals.add(30, "page:no_screen");
    }
    if headers.no_timezone {
        signals.add(20, "page:no_timezone");
    }
    if headers.datacenter {
        // Weak on purpose: people on VPNs, relays and office proxies exit from
        // hosting networks too. It tips a hit that already looks wrong.
        signals.add(30, "datacenter");
    }

    if headers.accept_language.is_none() {
        // A browser sends this on a navigation. A fetcher rarely bothers.
        signals.add(20, "no_accept_language");
    }
    if headers.accept.is_none() {
        signals.add(15, "no_accept");
    } else if headers.accept == Some("*/*") {
        signals.add(15, "accept_any");
    }
    if headers.from.is_some() {
        // `From` is a crawler contact address. No browser sends it.
        signals.add_class(35, "from_header", BotClass::Crawler);
    }

    // The Sec-Fetch and Sec-CH-UA families are sent by every current browser and
    // are hard to forge convincingly, so their absence *from a string that
    // claims to be a modern browser* is worth more than their absence generally.
    let claims_chromium = lower.contains("chrome/") || lower.contains("edg/");
    if claims_chromium && headers.sec_ch_ua.is_none() {
        signals.add(25, "chromium_without_sec_ch_ua");
    }
    if lower.contains("mozilla") && headers.sec_fetch_mode.is_none() {
        signals.add(10, "no_sec_fetch_mode");
    }

    signals
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The headers a current browser actually sends on a navigation.
    fn browser_headers() -> HeaderView<'static> {
        HeaderView {
            accept: Some("text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8"),
            accept_language: Some("en-GB,en;q=0.9"),
            sec_fetch_mode: Some("navigate"),
            sec_ch_ua: Some("\"Chromium\";v=\"124\", \"Google Chrome\";v=\"124\""),
            from: None,
            ..HeaderView::empty()
        }
    }

    const CHROME: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 \
                          (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

    #[test]
    fn a_browser_is_a_human() {
        let c = classify(CHROME, &browser_headers(), None);
        assert_eq!(c, Classification::Human);
        assert_eq!(c.table(), Table::Events);
    }

    #[test]
    fn an_older_browser_without_client_hints_is_still_a_human() {
        // Safari and Firefox send no Sec-CH-UA at all. Weak signals must not
        // add up to a bot on their own.
        let safari = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 \
                      (KHTML, like Gecko) Version/17.4 Safari/605.1.15";
        let headers = HeaderView {
            sec_ch_ua: None,
            ..browser_headers()
        };
        assert_eq!(classify(safari, &headers, None), Classification::Human);
    }

    #[test]
    fn a_privacy_hardened_browser_is_still_a_human() {
        // No Accept-Language, no client hints: 20 + 25 is under the threshold on
        // purpose. Losing real readers to a strict extension is the worse error.
        let headers = HeaderView {
            accept_language: None,
            sec_ch_ua: None,
            ..browser_headers()
        };
        assert!(classify(CHROME, &headers, None).is_human());
    }

    #[test]
    fn a_named_agent_beats_every_heuristic() {
        let ua = "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; GPTBot/1.2; \
                  +https://openai.com/gptbot)";
        let c = classify(ua, &HeaderView::empty(), None);
        assert_eq!(c.agent().map(|d| d.slug), Some("gptbot"));
        assert_eq!(c.table(), Table::AgentEvents);
        assert!(!c.is_human());
    }

    #[test]
    fn a_self_declared_agent_is_named_even_behind_a_browser_string() {
        let headers = HeaderView {
            signature_agent: Some("https://openai.com ChatGPT-User"),
            ..browser_headers()
        };
        let c = classify(CHROME, &headers, None);
        assert_eq!(c.agent().map(|d| d.slug), Some("chatgpt-user"));
    }

    #[test]
    fn libraries_are_bots() {
        for ua in [
            "curl/8.4.0",
            "Wget/1.21.4",
            "python-requests/2.31.0",
            "Go-http-client/2.0",
            "okhttp/4.12.0",
            "axios/1.6.8",
            "node-fetch/1.0 (+https://github.com/bitinn/node-fetch)",
            "Java/17.0.10",
        ] {
            let c = classify(ua, &HeaderView::empty(), None);
            assert!(
                matches!(c, Classification::SuspectedBot(_)),
                "expected a bot for `{ua}`, got {c:?}"
            );
            assert_eq!(c.table(), Table::BotEvents);
        }
    }

    #[test]
    fn headless_browsers_are_bots() {
        let ua = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) \
                  HeadlessChrome/124.0.0.0 Safari/537.36";
        let c = classify(ua, &browser_headers(), None);
        let signals = c.signals().expect("headless chrome must be flagged");
        assert!(signals.score >= BOT_THRESHOLD);
        assert!(signals.reasons.iter().any(|r| r.starts_with("headless:")));
    }

    #[test]
    fn an_unknown_crawler_is_suspected_not_named() {
        let ua = "Mozilla/5.0 (compatible; ExampleCorpCrawler/2.1; +https://example.com/crawler)";
        let c = classify(ua, &HeaderView::empty(), None);
        let signals = c
            .signals()
            .expect("a self-described crawler must be flagged");
        assert!(signals
            .reasons
            .iter()
            .any(|r| r == "self_described:crawler"));
        // Named beats scored: it must NOT have been attributed to a real agent.
        assert!(c.agent().is_none());
    }

    #[test]
    fn an_empty_user_agent_is_a_bot() {
        let c = classify("", &HeaderView::empty(), None);
        let signals = c.signals().unwrap();
        assert!(signals.reasons.iter().any(|r| r == "empty_user_agent"));
        assert!(!signals.reasons_joined().is_empty());
    }

    #[test]
    fn automated_chrome_with_real_headers_is_a_bot() {
        for (bits, reason) in [
            (1, "automation:webdriver"),
            (2, "automation:cdp"),
            (4, "automation:selenium"),
            (8, "automation:headless_brand"),
            (16, "automation:site"),
        ] {
            let headers = HeaderView {
                automation: bits,
                ..browser_headers()
            };
            let c = classify(CHROME, &headers, None);
            let signals = c.signals().expect("automation must be flagged");
            assert!(signals.is_bot());
            assert!(
                signals.reasons.iter().any(|r| r == reason),
                "{reasons:?}",
                reasons = signals.reasons
            );
            assert_eq!(c.table(), Table::BotEvents);
        }
        let all = score(
            CHROME,
            &HeaderView {
                automation: 31,
                ..browser_headers()
            },
        );
        assert_eq!(all.reasons.len(), 5);
        assert_eq!(all.score, 100);
    }

    #[test]
    fn automation_never_renames_an_agent() {
        let ua = "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko; compatible; GPTBot/1.2; \
                  +https://openai.com/gptbot)";
        let headers = HeaderView {
            automation: 1,
            ..browser_headers()
        };
        assert_eq!(
            classify(ua, &headers, None).agent().map(|d| d.slug),
            Some("gptbot")
        );
        assert!(classify(CHROME, &headers, None).agent().is_none());
    }

    #[test]
    fn the_score_saturates_rather_than_wrapping() {
        let s = score("", &HeaderView::empty());
        assert!(s.score <= 100);
        assert!(s.is_bot());
    }

    #[test]
    fn a_cubot_phone_is_a_human() {
        let ua = "Mozilla/5.0 (Linux; Android 10; CUBOT X30) AppleWebKit/537.36 (KHTML, like \
                  Gecko) Chrome/120.0.0.0 Mobile Safari/537.36";
        assert!(classify(ua, &browser_headers(), None).is_human());
    }

    #[test]
    fn each_declared_bot_gets_its_class() {
        for (ua, class) in [
            (
                "Mozilla/5.0 (compatible; UptimeRobot/2.0; http://www.uptimerobot.com/)",
                BotClass::Monitor,
            ),
            (
                "Pingdom.com_bot_version_1.4_(http://www.pingdom.com/)",
                BotClass::Monitor,
            ),
            ("WhatsApp/2.23.20.0", BotClass::Preview),
            (
                "Mozilla/5.0 (Windows NT 6.1; WOW64) SkypeUriPreview Preview/0.5",
                BotClass::Preview,
            ),
            (
                "Mozilla/5.0 (compatible; ExampleCrawler/1.0)",
                BotClass::Crawler,
            ),
            ("python-requests/2.31.0", BotClass::Tool),
            ("", BotClass::Tool),
            (
                "Mozilla/5.0 (X11; Linux x86_64) HeadlessChrome/124.0.0.0 Safari/537.36",
                BotClass::Automation,
            ),
        ] {
            let c = classify(ua, &HeaderView::empty(), None);
            assert_eq!(c.signals().map(|s| s.class), Some(class), "{ua}");
        }
    }

    #[test]
    fn automation_outranks_a_declared_class() {
        let headers = HeaderView {
            automation: 1,
            ..HeaderView::empty()
        };
        let c = classify(
            "Mozilla/5.0 (compatible; ExampleCrawler/1.0)",
            &headers,
            None,
        );
        assert_eq!(c.signals().map(|s| s.class), Some(BotClass::Automation));
    }

    #[test]
    fn more_tools_are_bots() {
        for ua in [
            "Python/3.12 aiohttp/3.9",
            "colly - https://github.com/gocolly/colly",
            "reqwest/0.12",
            "Dart/3.3 (dart:io)",
        ] {
            let c = classify(ua, &HeaderView::empty(), None);
            assert!(c.signals().is_some(), "{ua}");
        }
    }

    #[test]
    fn a_data_centre_address_alone_does_not_make_a_bot() {
        // A person on a VPN or a privacy relay: real headers, hosting network.
        let headers = HeaderView {
            datacenter: true,
            ..browser_headers()
        };
        assert!(classify(CHROME, &headers, None).is_human());
    }

    #[test]
    fn a_data_centre_address_tips_a_second_weak_signal() {
        for headers in [
            HeaderView {
                datacenter: true,
                accept_language: None,
                ..browser_headers()
            },
            HeaderView {
                datacenter: true,
                sec_ch_ua: None,
                ..browser_headers()
            },
            HeaderView {
                datacenter: true,
                no_screen: true,
                ..browser_headers()
            },
            HeaderView {
                datacenter: true,
                automation: 32,
                ..browser_headers()
            },
        ] {
            let c = classify(CHROME, &headers, None);
            let s = c.signals().expect("two weak signals make a bot");
            assert!(s.reasons.iter().any(|r| r == "datacenter"));
            assert_eq!(s.class, BotClass::Suspect);
        }
    }

    #[test]
    fn one_weak_page_signal_is_not_a_bot() {
        for headers in [
            HeaderView {
                no_screen: true,
                ..browser_headers()
            },
            HeaderView {
                no_timezone: true,
                ..browser_headers()
            },
            HeaderView {
                automation: 32,
                ..browser_headers()
            },
        ] {
            assert!(classify(CHROME, &headers, None).is_human());
        }
        let both = HeaderView {
            no_screen: true,
            no_timezone: true,
            ..browser_headers()
        };
        assert!(!classify(CHROME, &both, None).is_human());
    }

    #[test]
    fn a_signed_ai_browser_agent_is_its_own_class() {
        for value in [
            "\"https://chatgpt.com\"",
            "https://chatgpt.com",
            "https://chatgpt.com/",
        ] {
            let headers = HeaderView {
                signature_agent: Some(value),
                ..browser_headers()
            };
            let c = classify(CHROME, &headers, None);
            let s = c.signals().expect("an AI agent is not a person");
            assert_eq!(s.class, BotClass::AiAgent);
            assert_eq!(s.agent, Some("chatgpt-agent"));
            assert!(c.agent().is_none());
        }
        assert_eq!(ai_browser_agent("https://example.com"), None);
    }

    #[test]
    fn every_class_has_a_distinct_wire_name() {
        let names: std::collections::HashSet<_> =
            BotClass::all().iter().map(|c| c.as_str()).collect();
        assert_eq!(names.len(), BotClass::all().len());
        assert!(BotClass::Crawler.is_declared());
        assert!(!BotClass::Spoof.is_declared());
    }
}
