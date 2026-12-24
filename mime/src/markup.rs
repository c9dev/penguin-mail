//! schema.org markup read out of a mail's HTML: JSON-LD blocks and
//! microdata, as a generic tree of things for `mailrs_domain::booking` to
//! map. The markup is the sender's, so every read stops at a limit and
//! keeps what it had: 8 JSON-LD blocks of at most 64 KiB, 256 KiB of markup
//! in all, 2,000 `itemprop` elements, things nested 12 deep, 64 things.

use mailrs_domain::booking::{Thing, Value};
use serde_json::Value as Json;

use crate::html::{Piece, Tag, walk};

const BLOCKS: usize = 8;
const BLOCK_BYTES: usize = 64 * 1024;
const MARKUP_BYTES: usize = 256 * 1024;
const ITEMPROPS: usize = 2_000;
const DEPTH: usize = 12;
const THINGS: usize = 64;
/// A text value kept longer than the 512 characters a card shows would only
/// cost memory.
const KEPT_CHARS: usize = 1_024;
const LINKS: usize = 200;

fn short(text: &str) -> String {
    text.chars().take(KEPT_CHARS).collect()
}

/// The type name of `@type` or `itemtype`: the last path segment.
fn type_name(text: &str) -> Option<String> {
    let name = text.trim().rsplit(['/', '#']).next()?;
    (!name.is_empty()).then(|| name.to_string())
}

// ---- JSON-LD ----

fn from_json(json: &Json, depth: usize, out: &mut Vec<Thing>) {
    match json {
        Json::Array(items) => items.iter().for_each(|item| from_json(item, depth, out)),
        Json::Object(map) => {
            if let Some(Json::Array(graph)) = map.get("@graph") {
                graph.iter().for_each(|item| from_json(item, depth, out));
            }
            // A wrapper that only holds a graph is not a thing itself.
            if out.len() < THINGS && (map.contains_key("@type") || !map.contains_key("@graph")) {
                out.push(thing_of(map, depth));
            }
        }
        _ => {}
    }
}

fn thing_of(map: &serde_json::Map<String, Json>, depth: usize) -> Thing {
    let types = match map.get("@type") {
        Some(Json::String(t)) => type_name(t).into_iter().collect(),
        Some(Json::Array(list)) => list
            .iter()
            .filter_map(|t| t.as_str().and_then(type_name))
            .collect(),
        _ => vec![],
    };
    let mut thing = Thing {
        types,
        props: vec![],
    };
    for (name, value) in map {
        if name.starts_with('@') {
            continue;
        }
        add_json(&mut thing, name, value, depth);
    }
    thing
}

fn add_json(thing: &mut Thing, name: &str, value: &Json, depth: usize) {
    match value {
        Json::String(text) => thing
            .props
            .push((name.to_string(), Value::Text(short(text)))),
        Json::Number(n) => thing
            .props
            .push((name.to_string(), Value::Text(n.to_string()))),
        Json::Bool(b) => thing
            .props
            .push((name.to_string(), Value::Text(b.to_string()))),
        Json::Array(items) => items
            .iter()
            .for_each(|item| add_json(thing, name, item, depth)),
        Json::Object(map) if depth < DEPTH => {
            thing
                .props
                .push((name.to_string(), Value::Thing(thing_of(map, depth + 1))));
        }
        _ => {}
    }
}

// ---- microdata ----

struct Open {
    name: String,
    /// The properties this element's value is, by name.
    props: Vec<String>,
    /// The element's value when it is text: an attribute's, or the text it
    /// holds, gathered while `gather` is on.
    text: Option<String>,
    gather: bool,
    /// The thing an `itemscope` element opens.
    scope: Option<Thing>,
}

/// The value an element carries in an attribute: `content` of a `meta`,
/// `href` of a link, `datetime` of a `time`.
fn attribute_value(tag: &Tag<'_>) -> Option<Value> {
    let get = |name: &str| tag.attribute(name).map(short);
    match tag.name {
        "meta" => get("content").map(Value::Text),
        "a" | "area" | "link" => get("href").map(Value::Url),
        "img" | "source" | "audio" | "video" | "embed" | "iframe" | "track" => {
            get("src").map(Value::Url)
        }
        "data" | "meter" => get("value").map(Value::Text),
        "time" => get("datetime").map(Value::Text),
        _ => get("content").map(Value::Text),
    }
}

/// Files `value` under each name in `props` on the nearest open thing.
fn file_value(stack: &mut [Open], props: &[String], value: &Value) {
    if let Some(parent) = stack.iter_mut().rev().find_map(|o| o.scope.as_mut()) {
        for name in props {
            parent.props.push((name.clone(), value.clone()));
        }
    }
}

/// Every thing the HTML of a mail declares, in the order it declares them.
pub fn things(html: &str) -> Vec<Thing> {
    let mut out: Vec<Thing> = Vec::new();
    let mut budget = MARKUP_BYTES;
    let mut blocks = 0;
    let mut json: Option<String> = None;
    let mut stack: Vec<Open> = Vec::new();
    let mut itemprops = 0;
    walk(html, |piece| {
        if out.len() >= THINGS || budget == 0 {
            return;
        }
        match piece {
            Piece::Text(text) => {
                if let Some(block) = json.as_mut() {
                    // A block over the limit is dropped whole, not cut.
                    match block.len() + text.len() <= BLOCK_BYTES.min(budget) {
                        true => block.push_str(text),
                        false => {
                            block.clear();
                            block.push('\0');
                        }
                    }
                    return;
                }
                for open in stack.iter_mut().filter(|o| o.gather) {
                    if let Some(gathered) = open.text.as_mut()
                        && gathered.chars().count() < KEPT_CHARS
                    {
                        gathered.push_str(text);
                    }
                }
            }
            Piece::Tag(tag) if tag.closing => {
                if tag.name == "script" {
                    if let Some(block) = json.take()
                        && !block.starts_with('\0')
                    {
                        budget = budget.saturating_sub(block.len());
                        if let Ok(parsed) = serde_json::from_str::<Json>(&block) {
                            from_json(&parsed, 0, &mut out);
                        }
                    }
                    return;
                }
                let Some(at) = stack.iter().rposition(|o| o.name == tag.name) else {
                    return;
                };
                let closed: Vec<Open> = stack.drain(at..).collect();
                for open in closed.into_iter().rev() {
                    let value = match (open.scope, open.text) {
                        (Some(thing), _) => Value::Thing(thing),
                        (None, Some(text)) => Value::Text(short(&text)),
                        (None, None) => continue,
                    };
                    match (open.props.is_empty(), value) {
                        // A thing with no property name is a top-level one,
                        // unless it sits inside another thing.
                        (true, Value::Thing(thing)) => {
                            if stack.iter().all(|o| o.scope.is_none()) {
                                out.push(thing);
                            }
                        }
                        (false, value) => file_value(&mut stack, &open.props, &value),
                        _ => {}
                    }
                }
            }
            Piece::Tag(tag) => {
                if tag.name == "script" {
                    let ld = tag.attribute("type").is_some_and(|t| {
                        t.split(';')
                            .next()
                            .unwrap_or_default()
                            .trim()
                            .eq_ignore_ascii_case("application/ld+json")
                    });
                    if ld && blocks < BLOCKS {
                        blocks += 1;
                        json = Some(String::new());
                    }
                    return;
                }
                let scope = tag.attribute("itemscope").is_some();
                let props: Vec<String> = tag
                    .attribute("itemprop")
                    .map(|p| p.split_whitespace().map(str::to_string).collect())
                    .unwrap_or_default();
                if !scope && props.is_empty() {
                    return;
                }
                if !props.is_empty() {
                    itemprops += 1;
                    if itemprops > ITEMPROPS {
                        return;
                    }
                }
                let nested = stack.iter().filter(|o| o.scope.is_some()).count();
                let thing = (scope && nested < DEPTH).then(|| Thing {
                    types: tag
                        .attribute("itemtype")
                        .map(|t| t.split_whitespace().filter_map(type_name).collect())
                        .unwrap_or_default(),
                    props: vec![],
                });
                let given = (!props.is_empty() && thing.is_none())
                    .then(|| attribute_value(&tag))
                    .flatten();
                // A void element has no end tag to wait for: its value is
                // filed now.
                if crate::html::is_void(tag.name) {
                    if let Some(value) = &given {
                        file_value(&mut stack, &props, value);
                    }
                    return;
                }
                let gather = thing.is_none() && !props.is_empty() && given.is_none();
                let text = match (&given, gather) {
                    (Some(Value::Text(v) | Value::Url(v)), _) => Some(v.clone()),
                    (_, true) => Some(String::new()),
                    _ => None,
                };
                // Open elements are capped, so a page of unclosed ones costs
                // a bounded scan each, not a quadratic one.
                if stack.len() >= DEPTH * 2 {
                    return;
                }
                stack.push(Open {
                    name: tag.name.to_string(),
                    props,
                    text,
                    gather,
                    scope: thing,
                });
            }
        }
    });
    out
}

/// The links of a mail's HTML as its address and its words, for the rules
/// that read account mail. At most 200, words cut at 120 characters.
pub fn links(html: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut open: Option<(String, String)> = None;
    walk(html, |piece| match piece {
        Piece::Tag(tag) if tag.name == "a" && !tag.closing => {
            if let Some((href, words)) = open.take() {
                out.push((href, words));
            }
            if let Some(href) = tag.attribute("href").filter(|_| out.len() < LINKS) {
                open = Some((short(href), String::new()));
            }
        }
        Piece::Tag(tag) if tag.name == "a" => {
            if let Some((href, words)) = open.take() {
                out.push((href, words.split_whitespace().collect::<Vec<_>>().join(" ")));
            }
        }
        Piece::Text(text) => {
            if let Some((_, words)) = open.as_mut()
                && words.chars().count() < 120
            {
                words.push_str(text);
                words.push(' ');
            }
        }
        _ => {}
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of<'a>(thing: &'a Thing, name: &str) -> Option<&'a str> {
        thing.values(name).find_map(|v| match v {
            Value::Text(t) => Some(t.as_str()),
            _ => None,
        })
    }

    #[test]
    fn json_ld_blocks_become_things_with_nested_things() {
        let html = r#"<html><body><script type="application/ld+json">
            {"@context":"http://schema.org","@type":"FlightReservation","reservationNumber":"ABC123",
             "reservationFor":{"@type":"Flight","flightNumber":"1352","airline":{"@type":"Airline","iataCode":"TP"}},
             "checkinUrl":"https://tap.pt/c?a=1&reg=1"}</script></body></html>"#;
        let found = things(html);
        assert_eq!(found.len(), 1);
        assert!(found[0].is("FlightReservation"));
        assert_eq!(text_of(&found[0], "reservationNumber"), Some("ABC123"));
        let flight = found[0].thing(&["reservationFor"]).unwrap();
        assert_eq!(text_of(flight, "flightNumber"), Some("1352"));
        // Script text is not entity-decoded: `&reg` stays what the sender wrote.
        assert_eq!(
            text_of(&found[0], "checkinUrl"),
            Some("https://tap.pt/c?a=1&reg=1")
        );
    }

    #[test]
    fn a_graph_and_an_array_give_every_thing() {
        let html = r#"<script type="application/ld+json">{"@graph":[{"@type":"Order","orderNumber":"1"},{"@type":["Order","Thing"],"orderNumber":"2"}]}</script>
                      <script type="application/ld+json; charset=utf-8">[{"@type":"Invoice"}]</script>"#;
        let found = things(html);
        let kinds: Vec<_> = found.iter().map(|t| t.types[0].as_str()).collect();
        assert_eq!(kinds, ["Order", "Order", "Invoice"]);
    }

    #[test]
    fn microdata_builds_the_same_tree() {
        let html = r#"<div itemscope itemtype="http://schema.org/LodgingReservation">
            <meta itemprop="reservationNumber" content="H-77">
            <time itemprop="checkinTime" datetime="2026-10-16T15:00:00">Fri</time>
            <div itemprop="reservationFor" itemscope itemtype="http://schema.org/LodgingBusiness">
              <span itemprop="name">Hotel  Aurora</span>
              <a itemprop="url" href="https://aurora.example/">site</a>
              <div itemprop="address" itemscope itemtype="http://schema.org/PostalAddress">
                <span itemprop="addressLocality">Porto</span></div>
            </div></div>"#;
        let found = things(html);
        assert_eq!(found.len(), 1);
        let stay = &found[0];
        assert!(stay.is("LodgingReservation"));
        assert_eq!(text_of(stay, "reservationNumber"), Some("H-77"));
        assert_eq!(text_of(stay, "checkinTime"), Some("2026-10-16T15:00:00"));
        let hotel = stay.thing(&["reservationFor"]).unwrap();
        assert_eq!(text_of(hotel, "name").map(str::trim), Some("Hotel  Aurora"));
        assert_eq!(
            hotel.link(&["url"]).map(|u| u.as_str().to_string()),
            Some("https://aurora.example/".into())
        );
        assert_eq!(
            text_of(hotel.thing(&["address"]).unwrap(), "addressLocality"),
            Some("Porto")
        );
    }

    #[test]
    fn hostile_markup_stops_at_its_limits_and_keeps_what_it_read() {
        // A block over 64 KiB is dropped; the next one is still read.
        let big = format!(
            r#"<script type="application/ld+json">{{"@type":"Order","note":"{}"}}</script>"#,
            "x".repeat(70_000)
        );
        let good =
            r#"<script type="application/ld+json">{"@type":"Order","orderNumber":"1"}</script>"#;
        assert_eq!(things(&format!("{big}{good}")).len(), 1);
        // JSON nested 200 deep does not blow the stack.
        let deep = format!("{}1{}", r#"{"@type":"A","x":"#.repeat(200), "}".repeat(200));
        let html = format!(r#"<script type="application/ld+json">{deep}</script>{good}"#);
        assert!(things(&html).len() <= 2);
        // 10,000 itemprop elements: only 2,000 are read.
        let props: String = (0..10_000)
            .map(|i| format!(r#"<i itemprop="p{i}">v</i>"#))
            .collect();
        let html = format!(r#"<div itemscope itemtype="https://schema.org/Order">{props}</div>"#);
        let found = things(&html);
        assert_eq!(found[0].props.len(), ITEMPROPS);
        // More than eight blocks: the ninth is ignored.
        let many: String = (0..12).map(|_| good).collect();
        assert_eq!(things(&many).len(), BLOCKS);
        // A broken block is skipped.
        assert!(things(r#"<script type="application/ld+json">{"@type":</script>"#).is_empty());
    }

    #[test]
    fn a_megabyte_of_unclosed_things_finishes_fast() {
        let html =
            "<i itemscope itemtype=\"http://schema.org/Order\"><b itemprop=\"x\">".repeat(40_000);
        assert!(html.len() > 1_000_000);
        let started = std::time::Instant::now();
        let found = things(&html);
        // Under a second here in a debug build. A read that grows with the
        // square of the size takes far longer than this allows.
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "{:?}",
            started.elapsed()
        );
        assert!(found.len() <= THINGS);
    }

    #[test]
    fn links_come_with_their_words() {
        let html = r#"<p><a href="https://a.example/x">Reset <b>your</b> password</a> and <a href="/rel">rel</a></p>"#;
        let found = links(html);
        assert_eq!(
            found[0],
            (
                "https://a.example/x".to_string(),
                "Reset your password".to_string()
            )
        );
        assert_eq!(found[1].0, "/rel");
    }
}
