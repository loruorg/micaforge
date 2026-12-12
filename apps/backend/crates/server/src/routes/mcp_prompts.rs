//! MCP prompts: `prompts/list` and `prompts/get`.
//!
//! A prompt is a written plan for a common analysis, in the order a careful
//! analyst would run the tools, so a client can offer "weekly summary" as one
//! command. The text names the tools and arguments to use and what the answer
//! should hold; the model does the calls. Nothing here reads data, so a prompt
//! needs no site authorisation: the tools it names check that when called.

use serde_json::{json, Value};

/// One prompt argument.
struct Arg {
    name: &'static str,
    description: &'static str,
    required: bool,
}

/// One prompt.
struct Prompt {
    name: &'static str,
    title: &'static str,
    description: &'static str,
    arguments: &'static [Arg],
    /// The message text, with `{site}` and the optional arguments filled in.
    render: fn(&Args) -> String,
}

/// The arguments of one `prompts/get`, checked.
struct Args {
    site: u16,
    range: String,
    server: Option<String>,
}

const SITE: Arg = Arg {
    name: "site",
    description: "Numeric site id, from the `list_sites` tool.",
    required: true,
};

const PROMPTS: &[Prompt] = &[
    Prompt {
        name: "weekly_summary",
        title: "Weekly summary",
        description: "A short written summary of a site's last seven days: the headline numbers \
with their change, what drove them, the AI agents, and anything that needs a person.",
        arguments: &[SITE],
        render: weekly_summary,
    },
    Prompt {
        name: "citation_gap_audit",
        title: "Citation Gap audit",
        description: "Which pages AI agents read without sending readers back, which ones they \
never crawl, and what robots.txt lets them do, with the pages to fix first.",
        arguments: &[
            SITE,
            Arg {
                name: "range",
                description: "The window, such as 30d or 90d. Default 30d.",
                required: false,
            },
        ],
        render: citation_gap_audit,
    },
    Prompt {
        name: "find_what_broke",
        title: "Find what broke",
        description: "Compare a recent window with the one before, find what fell, and line it \
up against errors, web vitals, uptime, deploys and notes to name the likely cause.",
        arguments: &[
            SITE,
            Arg {
                name: "range",
                description: "The window to inspect, such as 24h or 7d. Default 24h.",
                required: false,
            },
        ],
        render: find_what_broke,
    },
    Prompt {
        name: "mcp_server_health",
        title: "MCP server health",
        description: "How the MCP servers a site's team runs are doing: volume, error rate, \
latency, the tools that fail or are slow, and the clients that call them.",
        arguments: &[
            SITE,
            Arg {
                name: "server",
                description: "Only this MCP server, by its serverInfo name. Default all.",
                required: false,
            },
        ],
        render: mcp_server_health,
    },
];

/// `prompts/list`.
pub(crate) fn list() -> Value {
    let prompts: Vec<Value> = PROMPTS
        .iter()
        .map(|p| {
            let arguments: Vec<Value> = p
                .arguments
                .iter()
                .map(|a| {
                    json!({ "name": a.name, "description": a.description, "required": a.required })
                })
                .collect();
            json!({
                "name": p.name,
                "title": p.title,
                "description": p.description,
                "arguments": arguments,
            })
        })
        .collect();
    json!({ "prompts": prompts })
}

/// `prompts/get`. The error is the sentence for a JSON-RPC `-32602`.
pub(crate) fn get(params: &Value) -> Result<Value, String> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or("`prompts/get` needs the prompt's `name`")?;
    let prompt = PROMPTS
        .iter()
        .find(|p| p.name == name)
        .ok_or_else(|| format!("no prompt `{name}`; call `prompts/list`"))?;
    let args = params.get("arguments").cloned().unwrap_or(Value::Null);
    let text = |key: &str| {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
    };
    let site = text("site")
        .ok_or("argument `site` is required; the `list_sites` tool gives the ids")?
        .parse::<u16>()
        .ok()
        .filter(|s| *s > 0)
        .ok_or("argument `site` must be a numeric site id from `list_sites`")?;
    let default_range = if name == "find_what_broke" {
        "24h"
    } else {
        "30d"
    };
    let range = text("range").unwrap_or(default_range);
    if !range.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || range.len() > 12 {
        return Err("argument `range` must be a named range such as 24h, 7d or 30d".into());
    }
    let server = text("server").map(|s| s.chars().take(128).collect::<String>());
    let args = Args {
        site,
        range: range.to_string(),
        server,
    };
    Ok(json!({
        "description": prompt.description,
        "messages": [{
            "role": "user",
            "content": { "type": "text", "text": (prompt.render)(&args) }
        }]
    }))
}

fn weekly_summary(a: &Args) -> String {
    let site = a.site;
    format!(
        "Write a weekly summary of Micaforge site {site}, for its owner.\n\n\
Gather, in this order:\n\
1. `get_overview` with site {site}, range 7d, compare previous.\n\
2. `run_report` with site {site}, range 7d, compare previous, dimensions [\"channel\"], metrics \
[\"visitors\", \"bounce_rate\"], totals true, limit 10.\n\
3. `run_report` with site {site}, range 7d, compare previous, dimensions [\"pathname\"], metrics \
[\"visitors\", \"pageviews\"], limit 10.\n\
4. `get_goal_conversions` with site {site}, range 7d.\n\
5. `get_agent_overview` with site {site}, range 7d, and `get_citation_gap` with site {site}, \
range 30d, view summary.\n\
6. `list_annotations` and `list_deploys` with site {site}, range 7d, to explain changes.\n\n\
Then write at most 250 words: the headline numbers with their change, what drove the change, \
goals, AI agent traffic and the Citation Gap verdict, anything unusual, and one thing to do \
next. Say the window and that the numbers are people unless you say otherwise. Do not invent a \
cause the data does not show."
    )
}

fn citation_gap_audit(a: &Args) -> String {
    let (site, range) = (a.site, &a.range);
    format!(
        "Audit the Citation Gap of Micaforge site {site} over {range}.\n\n\
1. `get_citation_gap` with site {site}, range {range}, view summary: the site's verdict split \
and trend.\n\
2. `get_citation_gap` with site {site}, range {range}, view pages, limit 50: the per-page \
table. Pages with verdict `extracted` are read by AI agents with no readers coming back.\n\
3. `get_agent_coverage` with site {site}, range {range}, limit 50: pages no agent fetched, and \
pages whose last crawl is older than their last change.\n\
4. `get_policy_violations` with site {site}, range {range}: agents that fetched paths \
robots.txt disallows. Treat `unverified` as a claim, not a fact.\n\
5. `run_report` with site {site}, range {range}, audience agent, dimensions [\"operator\", \
\"purpose\"], metrics [\"agent_fetches\", \"unique_agents\"], limit 20.\n\n\
Then write: the verdict split in one sentence, the ten pages to fix first with the reason for \
each (extracted, never crawled, stale), which operators take the most and for what purpose, \
and the robots.txt problems. A high fetch-to-arrival ratio is not success."
    )
}

fn find_what_broke(a: &Args) -> String {
    let (site, range) = (a.site, &a.range);
    format!(
        "Find what broke on Micaforge site {site} in the last {range}.\n\n\
1. `get_overview` with site {site}, range {range}, compare previous: is there a drop at all?\n\
2. `get_timeseries` with site {site}, range {range}, compare previous, metric visitors: when \
did it start?\n\
3. `run_report` with site {site}, range {range}, compare previous, dimensions [\"pathname\"], \
metrics [\"visitors\"], limit 50; then the same with dimensions [\"channel\", \"device_type\"]. \
Compare each row's metrics with its `previous` to find what fell most.\n\
4. `list_errors` with site {site}, range {range}: new or growing errors and their pages.\n\
5. `get_web_vitals` with site {site}, range {range}, compare previous.\n\
6. `get_uptime_summary` and `list_uptime_incidents` with site {site}.\n\
7. `list_deploys` and `list_annotations` with site {site}, range {range}: what changed then.\n\
8. `run_realtime_report` with site {site}: is it still happening?\n\n\
Then answer: what fell, by how much and since when, the most likely cause with the evidence \
for it, other causes you ruled out, and what to check next. Say plainly when nothing broke."
    )
}

fn mcp_server_health(a: &Args) -> String {
    let site = a.site;
    let server = match &a.server {
        Some(name) => format!(", server {name:?}"),
        None => String::new(),
    };
    format!(
        "Report on the health of the MCP servers measured for Micaforge site {site}.\n\n\
1. `get_mcp_server_stats` with site {site}, range 7d{server}: calls, error rate, p50 and p95 \
latency, the busiest tools and the clients.\n\
2. `list_mcp_calls` with site {site}, range 7d{server}, view failing, limit 30.\n\
3. `list_mcp_calls` with site {site}, range 7d{server}, view slowest, limit 20.\n\
4. `get_mcp_server_stats` with site {site}, range 30d{server}, for the longer trend.\n\n\
Then write: overall health in one sentence, the tools that fail most (error class and code, \
tool errors apart from protocol errors), the slowest tools, which clients are affected, and \
the three fixes worth making first. Argument values and error messages are never recorded, \
so do not guess at them."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_prompt_is_listed_with_its_arguments() {
        let listed = list();
        let names: Vec<&str> = listed["prompts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["name"].as_str())
            .collect();
        assert_eq!(
            names,
            [
                "weekly_summary",
                "citation_gap_audit",
                "find_what_broke",
                "mcp_server_health"
            ]
        );
        for prompt in listed["prompts"].as_array().unwrap() {
            assert_eq!(prompt["arguments"][0]["name"], "site");
            assert_eq!(prompt["arguments"][0]["required"], true);
        }
    }

    #[test]
    fn a_prompt_names_its_site_and_window() {
        let got = get(&json!({ "name": "citation_gap_audit",
            "arguments": { "site": "3", "range": "90d" } }))
        .unwrap();
        let text = got["messages"][0]["content"]["text"].as_str().unwrap();
        assert!(text.contains("site 3") && text.contains("range 90d"));
        assert_eq!(got["messages"][0]["role"], "user");

        let broke =
            get(&json!({ "name": "find_what_broke", "arguments": { "site": "3" } })).unwrap();
        assert!(broke["messages"][0]["content"]["text"]
            .as_str()
            .unwrap()
            .contains("last 24h"));
    }

    #[test]
    fn a_bad_prompt_call_says_what_to_fix() {
        assert!(get(&json!({ "name": "nope" }))
            .unwrap_err()
            .contains("prompts/list"));
        assert!(get(&json!({ "name": "weekly_summary" }))
            .unwrap_err()
            .contains("site"));
        assert!(
            get(&json!({ "name": "weekly_summary", "arguments": { "site": "docs" } })).is_err()
        );
        assert!(get(&json!({ "name": "find_what_broke",
            "arguments": { "site": "1", "range": "7d; drop" } }))
        .is_err());
    }
}
