//! The edge between an outside MCP client and the app's tools. A client
//! is a program somebody else wrote, driven by a model that reads mail
//! strangers wrote, so every call is checked here before a tool sees it:
//! the tool must be on the list, and the input must fit the tool's own
//! schema and stay inside size limits.

use serde_json::Value;

use crate::{BoxFuture, ToolHost, ToolOutcome, ToolSpec};

/// The most an input may weigh once written out as JSON.
pub const MAX_INPUT: usize = 512 * 1024;
/// The most characters one string may hold.
pub const MAX_STRING: usize = 200_000;
/// The most items one list may hold.
pub const MAX_ITEMS: usize = 200;
const MAX_DEPTH: usize = 8;

/// Offers only the listed tools of `inner`, and runs a call only when its
/// input passes [`check_input`].
pub struct Guarded<H> {
    inner: H,
    allowed: &'static [&'static str],
}

impl<H: ToolHost> Guarded<H> {
    pub fn new(inner: H, allowed: &'static [&'static str]) -> Self {
        Guarded { inner, allowed }
    }
}

impl<H: ToolHost> ToolHost for Guarded<H> {
    fn specs(&self) -> Vec<ToolSpec> {
        let mut specs = self.inner.specs();
        specs.retain(|spec| self.allowed.contains(&spec.name.as_str()));
        for spec in &mut specs {
            // The assistant asks its user first; this client acts at once.
            spec.description = spec
                .description
                .replace(
                    " The user approves it first, and can undo it",
                    " The user can undo it",
                )
                .replace(" The user approves it first.", "")
                .replace(" The user approves files from this computer first.", "");
        }
        specs
    }

    fn call(&self, name: String, input: Value) -> BoxFuture<ToolOutcome> {
        let Some(spec) = self.specs().into_iter().find(|spec| spec.name == name) else {
            return Box::pin(
                async move { ToolOutcome::Err(format!("there is no tool called {name}")) },
            );
        };
        let input = if input.is_null() {
            Value::Object(Default::default())
        } else {
            input
        };
        if let Err(problem) = check_input(&spec.input_schema, &input) {
            tracing::info!(tool = %name, "outside tool call refused: bad input");
            return Box::pin(async move { ToolOutcome::Err(problem) });
        }
        let call = self.inner.call(name.clone(), input);
        Box::pin(async move {
            let outcome = call.await;
            // The name and the result's kind only: never the arguments,
            // which hold message text and addresses.
            tracing::info!(tool = %name, ok = !matches!(outcome, ToolOutcome::Err(_)), "outside tool call");
            outcome
        })
    }
}

/// Checks `input` against the JSON Schema subset the tools use: `type`,
/// `properties`, `required`, `additionalProperties: false`, `items`,
/// `enum`, `minimum` and `maximum`, plus the size limits above.
pub fn check_input(schema: &Value, input: &Value) -> Result<(), String> {
    if !input.is_object() {
        return Err("the input must be an object".into());
    }
    if input.to_string().len() > MAX_INPUT {
        return Err(format!("the input is over {} KiB", MAX_INPUT / 1024));
    }
    check(schema, input, "input", 0)
}

fn check(schema: &Value, value: &Value, at: &str, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!("`{at}` is nested too deep"));
    }
    if let Some(choices) = schema.get("enum").and_then(Value::as_array)
        && !choices.contains(value)
    {
        return Err(format!("`{at}` is not one of the allowed values"));
    }
    let wrong = |what: &str| Err(format!("`{at}` must be {what}"));
    match schema.get("type").and_then(Value::as_str) {
        Some("string") => match value.as_str() {
            Some(text) if text.chars().count() > MAX_STRING => {
                return Err(format!("`{at}` is over {MAX_STRING} characters"));
            }
            Some(_) => {}
            None => return wrong("a string"),
        },
        Some("boolean") if !value.is_boolean() => return wrong("true or false"),
        Some("integer") | Some("number") => {
            let Some(number) = value.as_f64() else {
                return wrong("a number");
            };
            if schema.get("type").and_then(Value::as_str) == Some("integer")
                && number.fract() != 0.0
            {
                return wrong("a whole number");
            }
            let bound = |key| schema.get(key).and_then(Value::as_f64);
            if bound("minimum").is_some_and(|least| number < least)
                || bound("maximum").is_some_and(|most| number > most)
            {
                return Err(format!("`{at}` is out of range"));
            }
        }
        Some("array") => {
            let Some(items) = value.as_array() else {
                return wrong("a list");
            };
            if items.len() > MAX_ITEMS {
                return Err(format!("`{at}` holds more than {MAX_ITEMS} items"));
            }
            if let Some(each) = schema.get("items") {
                for (n, item) in items.iter().enumerate() {
                    check(each, item, &format!("{at}[{n}]"), depth + 1)?;
                }
            }
        }
        Some("object") => {
            let Some(fields) = value.as_object() else {
                return wrong("an object");
            };
            let known = schema.get("properties").and_then(Value::as_object);
            for key in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !fields.contains_key(key) {
                    return Err(format!("`{at}.{key}` is missing"));
                }
            }
            for (key, field) in fields {
                match known.and_then(|known| known.get(key)) {
                    Some(each) => check(each, field, &format!("{at}.{key}"), depth + 1)?,
                    None if schema.get("additionalProperties") == Some(&Value::Bool(false)) => {
                        return Err(format!("`{at}.{key}` is not an argument of this tool"));
                    }
                    None => {}
                }
            }
        }
        _ => {}
    }
    Ok(())
}
