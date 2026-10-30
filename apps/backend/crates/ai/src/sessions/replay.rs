//! What a recording says a person did, as moments a model can read.
//!
//! The event stream says which pages were seen and which events fired. A
//! recording also says what was clicked, which fields were typed into and what
//! the page showed back, and that is most of what a question such as "did they
//! compare plans first?" turns on. This module walks the frames
//! [`micaforge_query::replay::reading_frames`] returns, keeps the page's nodes
//! in a map so a click on node 412 can be named "button \"Compare plans\"",
//! and writes one [`Moment`] per act.
//!
//! What is never written: a field's value (the recorder masks them, and this
//! reads none of them anyway), text the recorder masked, and anything inside
//! a blocked element. A label comes from the element's own accessible name,
//! its text or its field name, cut short.

use std::collections::HashMap;

use micaforge_query::replay::Frame;
use serde_json::Value as Json;

/// Most moments one recording gives.
pub const MAX_MOMENTS: usize = 60;

/// Longest label, in characters.
const MAX_LABEL: usize = 48;

/// Longest text the page showed that is quoted, in characters.
const MAX_SHOWN: usize = 100;

/// Nodes walked to find an element's text.
const MAX_TEXT_NODES: usize = 200;

/// Ancestors climbed to find the control a click landed in.
const MAX_CLIMB: usize = 6;

/// Nodes one recording may hold in the map, so a page that adds nodes for
/// ever cannot grow it without bound.
const MAX_NODES: usize = 200_000;

/// rrweb event types.
const FULL_SNAPSHOT: u8 = 2;
const INCREMENTAL: u8 = 3;

/// rrweb incremental sources.
const MUTATION: u64 = 0;
const MOUSE_INTERACTION: u64 = 2;
const INPUT: u64 = 5;

/// rrweb mouse interaction types.
const CLICK: u64 = 2;
const DOUBLE_CLICK: u64 = 4;

/// rrweb serialized node types.
const ELEMENT: u64 = 2;
const TEXT: u64 = 3;

/// One thing a person did, or the page showed them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    /// When, epoch milliseconds.
    pub t: i64,
    /// What, in a few words.
    pub text: String,
}

/// One node of the page, as much of it as a label needs.
#[derive(Debug, Default)]
struct Node {
    parent: Option<i64>,
    children: Vec<i64>,
    /// Lowercase tag name; empty for a text node.
    tag: String,
    /// The attributes a label can come from.
    attrs: HashMap<String, String>,
    /// A text node's text.
    text: String,
}

/// The page as the recording has built it so far.
#[derive(Debug, Default)]
struct Page {
    nodes: HashMap<i64, Node>,
}

/// The attributes kept on a node. Nothing else is read.
const KEPT: &[&str] = &[
    "id",
    "name",
    "type",
    "role",
    "aria-label",
    "title",
    "alt",
    "placeholder",
    "href",
    "aria-live",
    "class",
    "data-mf-block",
];

impl Page {
    fn clear(&mut self) {
        self.nodes.clear();
    }

    /// Add a serialized subtree under `parent`.
    fn add(&mut self, root: &Json, parent: Option<i64>) -> Option<i64> {
        let root_id = root.get("id").and_then(Json::as_i64)?;
        let mut stack: Vec<(&Json, Option<i64>)> = vec![(root, parent)];
        while let Some((value, parent)) = stack.pop() {
            if self.nodes.len() >= MAX_NODES {
                break;
            }
            let Some(id) = value.get("id").and_then(Json::as_i64) else {
                continue;
            };
            let kind = value.get("type").and_then(Json::as_u64).unwrap_or(0);
            let mut node = Node {
                parent,
                ..Node::default()
            };
            if kind == ELEMENT {
                node.tag = value
                    .get("tagName")
                    .and_then(Json::as_str)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if let Some(attrs) = value.get("attributes").and_then(Json::as_object) {
                    for (k, v) in attrs {
                        if KEPT.contains(&k.as_str()) {
                            if let Some(s) = v.as_str() {
                                node.attrs.insert(k.clone(), s.to_string());
                            }
                        }
                    }
                }
            } else if kind == TEXT {
                // Style text is CSS, not words on the page.
                let is_style = value.get("isStyle").and_then(Json::as_bool) == Some(true);
                if !is_style {
                    node.text = value
                        .get("textContent")
                        .and_then(Json::as_str)
                        .unwrap_or_default()
                        .to_string();
                }
            }
            if let Some(p) = parent.and_then(|p| self.nodes.get_mut(&p)) {
                p.children.push(id);
            }
            self.nodes.insert(id, node);
            if let Some(children) = value.get("childNodes").and_then(Json::as_array) {
                for child in children.iter().rev() {
                    stack.push((child, Some(id)));
                }
            }
        }
        Some(root_id)
    }

    fn remove(&mut self, id: i64) {
        if let Some(node) = self.nodes.remove(&id) {
            if let Some(p) = node.parent.and_then(|p| self.nodes.get_mut(&p)) {
                p.children.retain(|c| *c != id);
            }
        }
    }

    /// Whether `id` or an ancestor is blocked by the site.
    fn blocked(&self, id: i64) -> bool {
        let mut at = Some(id);
        let mut steps = 0;
        while let (Some(i), true) = (at, steps < 64) {
            let Some(node) = self.nodes.get(&i) else {
                return false;
            };
            if node.attrs.contains_key("data-mf-block")
                || class_has(node.attrs.get("class"), "mf-block")
            {
                return true;
            }
            at = node.parent;
            steps += 1;
        }
        false
    }

    /// The visible text under `id`, cut short, with masked text left out.
    fn text_of(&self, id: i64) -> String {
        let mut out = String::new();
        let mut stack = vec![id];
        let mut seen = 0;
        while let Some(i) = stack.pop() {
            seen += 1;
            if seen > MAX_TEXT_NODES || out.chars().count() > MAX_LABEL {
                break;
            }
            let Some(node) = self.nodes.get(&i) else {
                continue;
            };
            if matches!(node.tag.as_str(), "script" | "style" | "noscript" | "svg") {
                continue;
            }
            if !node.text.trim().is_empty() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(node.text.trim());
            }
            for child in node.children.iter().rev() {
                stack.push(*child);
            }
        }
        clean(&out)
    }

    /// The element a click on `id` meant: the nearest control above it, or
    /// the node itself.
    fn control_of(&self, id: i64) -> i64 {
        let mut at = id;
        for _ in 0..MAX_CLIMB {
            let Some(node) = self.nodes.get(&at) else {
                break;
            };
            if is_control(node) {
                return at;
            }
            match node.parent {
                Some(p) => at = p,
                None => break,
            }
        }
        id
    }

    /// "button \"Compare plans\"", "link \"Docs\" (/docs)", "field \"email\"".
    fn describe(&self, id: i64) -> String {
        if self.blocked(id) {
            return "a blocked element".to_string();
        }
        let Some(node) = self.nodes.get(&id) else {
            return "an element".to_string();
        };
        let role = node.attrs.get("role").map(String::as_str).unwrap_or("");
        let kind = match (node.tag.as_str(), role) {
            (_, "button") | ("button", _) | ("summary", _) => "button",
            (_, "link") | ("a", _) => "link",
            (_, "tab") => "tab",
            (_, "menuitem") => "menu item",
            (_, "checkbox") => "checkbox",
            (_, "radio") => "option",
            ("select", _) => "list",
            ("textarea", _) => "field",
            ("input", _) => match node.attrs.get("type").map(String::as_str) {
                Some("checkbox") => "checkbox",
                Some("radio") => "option",
                Some("submit" | "button" | "reset" | "image") => "button",
                _ => "field",
            },
            ("img", _) => "image",
            ("label", _) => "label",
            _ => "",
        };

        let attr = |k: &str| {
            node.attrs
                .get(k)
                .map(|v| clean(v))
                .filter(|v| !v.is_empty())
        };
        let text = if kind == "field" || kind == "list" {
            // A field's text is what was typed into it. Its name is not.
            None
        } else {
            Some(self.text_of(id)).filter(|t| !t.is_empty())
        };
        let label = attr("aria-label")
            .or_else(|| attr("title"))
            .or_else(|| attr("alt"))
            .or(text)
            .or_else(|| attr("placeholder"))
            .or_else(|| attr("name"))
            .or_else(|| attr("id"));

        let mut out = match (kind, label) {
            ("", Some(label)) => format!("\"{label}\""),
            ("", None) => format!(
                "a {} element",
                if node.tag.is_empty() {
                    "page"
                } else {
                    &node.tag
                }
            ),
            (kind, Some(label)) => format!("{kind} \"{label}\""),
            (kind, None) => format!("a {kind}"),
        };
        if kind == "link" {
            if let Some(path) = node.attrs.get("href").and_then(|h| path_of(h)) {
                out.push_str(&format!(" ({path})"));
            }
        }
        out
    }

    /// Text a mutation put in front of the person that reads as the page
    /// answering: an alert, a dialog, a toast, an error message.
    fn shown(&self, id: i64) -> Option<String> {
        if self.blocked(id) {
            return None;
        }
        let node = self.nodes.get(&id)?;
        let role = node.attrs.get("role").map(String::as_str).unwrap_or("");
        let class = node.attrs.get("class");
        let speaks = matches!(role, "alert" | "alertdialog" | "status" | "dialog")
            || node.tag == "dialog"
            || node.attrs.get("aria-live").map(String::as_str) == Some("assertive")
            || ["error", "alert", "toast", "warning", "notice"]
                .iter()
                .any(|word| class_has(class, word));
        if !speaks {
            return None;
        }
        let text = self.text_of(id);
        if text.is_empty() {
            return None;
        }
        Some(cut(&text, MAX_SHOWN))
    }
}

fn is_control(node: &Node) -> bool {
    matches!(
        node.tag.as_str(),
        "a" | "button" | "input" | "select" | "textarea" | "label" | "summary"
    ) || matches!(
        node.attrs.get("role").map(String::as_str),
        Some("button" | "link" | "tab" | "menuitem" | "checkbox" | "radio" | "option" | "switch")
    )
}

/// Whether a class attribute holds `word` as a whole class or as a `-`/`_`
/// part of one (`form-error`, `toast_container`).
fn class_has(class: Option<&String>, word: &str) -> bool {
    class.is_some_and(|c| {
        c.split_whitespace()
            .any(|name| name == word || name.split(['-', '_']).any(|part| part == word))
    })
}

/// One line, short, with masked text left out.
///
/// The recorder writes masked text as a run of one character (`*` or `•`);
/// a label made only of those says nothing and is dropped.
fn clean(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let masked = one_line.chars().all(|c| matches!(c, '*' | '•' | ' ' | '█'));
    if masked {
        return String::new();
    }
    cut(&one_line, MAX_LABEL)
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max - 1).collect();
    out.push('…');
    out
}

/// The path of a link, without its query or its host: enough to say where it
/// went, and nothing a query string might carry.
fn path_of(href: &str) -> Option<String> {
    let rest = href
        .split_once("://")
        .map(|(_, r)| r.find('/').map(|i| &r[i..]).unwrap_or("/"))
        .unwrap_or(href);
    let path = rest.split(['?', '#']).next().unwrap_or("");
    if !path.starts_with('/') {
        return None;
    }
    Some(cut(path, MAX_LABEL))
}

/// The moments of one recording, oldest first.
///
/// Consecutive input into one field is one moment, because a person typing a
/// word is one act and the recorder writes one frame per keystroke; the same
/// click repeated is one moment with a count.
pub fn digest(frames: &[Frame]) -> Vec<Moment> {
    let mut page = Page::default();
    let mut moments = Moments::default();
    let mut last_input: Option<i64> = None;

    for frame in frames {
        let Ok(data) = serde_json::from_str::<Json>(&frame.data) else {
            continue;
        };
        match frame.kind {
            FULL_SNAPSHOT => {
                page.clear();
                if let Some(node) = data.get("node") {
                    page.add(node, None);
                }
                last_input = None;
            }
            INCREMENTAL => match data.get("source").and_then(Json::as_u64) {
                Some(MUTATION) => {
                    for r in data
                        .get("removes")
                        .and_then(Json::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let Some(id) = r.get("id").and_then(Json::as_i64) {
                            page.remove(id);
                        }
                    }
                    let mut added = Vec::new();
                    for a in data
                        .get("adds")
                        .and_then(Json::as_array)
                        .into_iter()
                        .flatten()
                    {
                        let parent = a.get("parentId").and_then(Json::as_i64);
                        if let Some(id) = a.get("node").and_then(|n| page.add(n, parent)) {
                            added.push(id);
                        }
                    }
                    for t in data
                        .get("texts")
                        .and_then(Json::as_array)
                        .into_iter()
                        .flatten()
                    {
                        let id = t.get("id").and_then(Json::as_i64);
                        if let Some(node) = id.and_then(|i| page.nodes.get_mut(&i)) {
                            node.text = t
                                .get("value")
                                .and_then(Json::as_str)
                                .unwrap_or_default()
                                .to_string();
                        }
                    }
                    for a in data
                        .get("attributes")
                        .and_then(Json::as_array)
                        .into_iter()
                        .flatten()
                    {
                        let id = a.get("id").and_then(Json::as_i64);
                        let Some(node) = id.and_then(|i| page.nodes.get_mut(&i)) else {
                            continue;
                        };
                        for (k, v) in a
                            .get("attributes")
                            .and_then(Json::as_object)
                            .into_iter()
                            .flatten()
                        {
                            if !KEPT.contains(&k.as_str()) {
                                continue;
                            }
                            match v.as_str() {
                                Some(s) => node.attrs.insert(k.clone(), s.to_string()),
                                None => node.attrs.remove(k),
                            };
                        }
                    }
                    for id in added {
                        if let Some(text) = page.shown(id) {
                            moments.push(frame.t, format!("the page showed \"{text}\""));
                        }
                    }
                }
                Some(MOUSE_INTERACTION) => {
                    let kind = data.get("type").and_then(Json::as_u64);
                    let Some(id) = data.get("id").and_then(Json::as_i64) else {
                        continue;
                    };
                    let verb = match kind {
                        Some(CLICK) => "clicked",
                        Some(DOUBLE_CLICK) => "double-clicked",
                        _ => continue,
                    };
                    let target = page.describe(page.control_of(id));
                    moments.push(frame.t, format!("{verb} {target}"));
                    last_input = None;
                }
                Some(INPUT) => {
                    let Some(id) = data.get("id").and_then(Json::as_i64) else {
                        continue;
                    };
                    let field = page.describe(id);
                    let text = match data.get("isChecked").and_then(Json::as_bool) {
                        Some(true) if !has_text(&data) => format!("checked {field}"),
                        Some(false) if !has_text(&data) => format!("unchecked {field}"),
                        _ if last_input == Some(id) => continue,
                        _ => format!("typed into {field}"),
                    };
                    last_input = Some(id);
                    moments.push(frame.t, text);
                }
                _ => {}
            },
            _ => {}
        }
    }
    moments.list
}

/// Moments as they are collected, with a repeat folded into the one before.
#[derive(Default)]
struct Moments {
    list: Vec<Moment>,
    /// How many times the last moment happened in a row.
    repeats: usize,
    /// The last moment's text without its count.
    last: String,
}

impl Moments {
    fn push(&mut self, t: i64, text: String) {
        if let Some(last) = self.list.last_mut().filter(|_| self.last == text) {
            self.repeats += 1;
            last.text = format!("{text} ×{}", self.repeats);
            return;
        }
        if self.list.len() >= MAX_MOMENTS {
            return;
        }
        self.list.push(Moment {
            t,
            text: text.clone(),
        });
        self.repeats = 1;
        self.last = text;
    }
}

/// Whether an input frame carries text rather than only a checked state.
fn has_text(data: &Json) -> bool {
    data.get("text")
        .and_then(Json::as_str)
        .is_some_and(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn frame(t: i64, kind: u8, data: Json) -> Frame {
        Frame {
            t,
            kind,
            data: data.to_string(),
        }
    }

    fn el(id: i64, tag: &str, attrs: Json, children: Vec<Json>) -> Json {
        json!({ "type": 2, "id": id, "tagName": tag, "attributes": attrs, "childNodes": children })
    }

    fn text(id: i64, value: &str) -> Json {
        json!({ "type": 3, "id": id, "textContent": value })
    }

    fn snapshot() -> Frame {
        let body = el(
            2,
            "body",
            json!({}),
            vec![
                el(
                    3,
                    "button",
                    json!({ "class": "cta" }),
                    vec![el(4, "span", json!({}), vec![text(5, " Compare\n plans ")])],
                ),
                el(
                    6,
                    "a",
                    json!({ "href": "https://acme.test/pricing?ref=x" }),
                    vec![text(7, "Pricing")],
                ),
                el(
                    8,
                    "input",
                    json!({ "type": "email", "name": "email" }),
                    vec![],
                ),
                el(
                    9,
                    "input",
                    json!({ "type": "checkbox", "aria-label": "Yearly billing" }),
                    vec![],
                ),
                el(
                    10,
                    "div",
                    json!({ "data-mf-block": "" }),
                    vec![el(11, "button", json!({}), vec![text(12, "Secret")])],
                ),
                el(13, "p", json!({}), vec![text(14, "*******")]),
            ],
        );
        frame(
            0,
            2,
            json!({ "node": { "type": 0, "id": 1, "childNodes": [body] } }),
        )
    }

    fn click(t: i64, id: i64) -> Frame {
        frame(
            t,
            3,
            json!({ "source": 2, "type": 2, "id": id, "x": 1, "y": 1 }),
        )
    }

    #[test]
    fn a_click_names_the_control_it_landed_in() {
        let moments = digest(&[snapshot(), click(10, 5), click(20, 7)]);
        assert_eq!(moments[0].text, "clicked button \"Compare plans\"");
        assert_eq!(moments[1].text, "clicked link \"Pricing\" (/pricing)");
    }

    #[test]
    fn typing_is_one_moment_per_field_and_never_says_what() {
        let typed = |t, value: &str| {
            frame(
                t,
                3,
                json!({ "source": 5, "id": 8, "text": value, "isChecked": false }),
            )
        };
        let moments = digest(&[
            snapshot(),
            typed(10, "a"),
            typed(11, "ab"),
            typed(12, "abc"),
            frame(
                20,
                3,
                json!({ "source": 5, "id": 9, "text": "", "isChecked": true }),
            ),
        ]);
        assert_eq!(moments.len(), 2);
        assert_eq!(moments[0].text, "typed into field \"email\"");
        assert_eq!(moments[1].text, "checked checkbox \"Yearly billing\"");
        assert!(moments.iter().all(|m| !m.text.contains("abc")));
    }

    #[test]
    fn blocked_and_masked_content_is_never_quoted() {
        let moments = digest(&[snapshot(), click(10, 12), click(20, 14)]);
        assert_eq!(moments[0].text, "clicked a blocked element");
        assert!(!moments[1].text.contains('*'));
    }

    #[test]
    fn repeated_clicks_collapse_with_a_count() {
        let moments = digest(&[snapshot(), click(10, 5), click(11, 5), click(12, 5)]);
        assert_eq!(moments.len(), 1);
        assert_eq!(moments[0].text, "clicked button \"Compare plans\" ×3");
    }

    #[test]
    fn an_added_error_message_is_what_the_page_showed() {
        let add = frame(
            30,
            3,
            json!({
                "source": 0,
                "adds": [{
                    "parentId": 2,
                    "node": el(20, "div", json!({ "role": "alert" }), vec![text(21, "Card declined")])
                }],
                "removes": [], "texts": [], "attributes": []
            }),
        );
        let moments = digest(&[snapshot(), add]);
        assert_eq!(moments[0].text, "the page showed \"Card declined\"");
    }

    #[test]
    fn a_link_path_drops_the_host_and_the_query() {
        assert_eq!(path_of("https://a.test/x/y?q=1#h").as_deref(), Some("/x/y"));
        assert_eq!(path_of("/docs#top").as_deref(), Some("/docs"));
        assert_eq!(path_of("mailto:a@b.test"), None);
    }
}
