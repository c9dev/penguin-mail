use std::sync::Arc;

use serde_json::{Value, json};

use super::FakeHost;
use crate::guard::{Guarded, MAX_INPUT, MAX_ITEMS, MAX_STRING, check_input};
use crate::{ToolHost, ToolOutcome, ToolSpec};

/// A host with one listed tool and one not listed.
struct Two(Arc<FakeHost>);

impl ToolHost for Two {
    fn specs(&self) -> Vec<ToolSpec> {
        let mut specs = self.0.specs();
        specs[0].description = "Sends it. The user approves it first.".into();
        specs[0].input_schema = json!({
            "type": "object",
            "properties": {
                "query": {"type": "string"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 100},
                "mode": {"type": "string", "enum": ["a", "b"]},
                "targets": {"type": "array", "items": {
                    "type": "object",
                    "properties": {"id": {"type": "string"}},
                    "required": ["id"],
                    "additionalProperties": false}},
                "yes": {"type": "boolean"}
            },
            "required": ["query"],
            "additionalProperties": false,
        });
        specs
    }

    fn call(&self, name: String, input: Value) -> crate::BoxFuture<ToolOutcome> {
        self.0.call(name, input)
    }
}

fn guarded() -> (Guarded<Two>, Arc<FakeHost>) {
    let inner = Arc::new(FakeHost::default());
    (Guarded::new(Two(inner.clone()), &["search_mail"]), inner)
}

async fn refused(input: Value) -> String {
    let (host, inner) = guarded();
    let ToolOutcome::Err(why) = host.call("search_mail".into(), input).await else {
        panic!("the call ran");
    };
    assert!(inner.calls().is_empty(), "the tool never saw it");
    why
}

#[tokio::test]
async fn only_listed_tools_are_offered_or_run() {
    let (host, inner) = guarded();
    let names: Vec<_> = host.specs().into_iter().map(|s| s.name).collect();
    assert_eq!(names, ["search_mail"]);
    let ToolOutcome::Err(why) = host.call("fail".into(), json!({})).await else {
        panic!("an unlisted tool ran");
    };
    assert_eq!(why, "there is no tool called fail");
    assert!(inner.calls().is_empty());
}

#[tokio::test]
async fn a_good_call_reaches_the_tool_and_the_ask_is_gone_from_its_description() {
    let (host, inner) = guarded();
    let outcome = host
        .call("search_mail".into(), json!({"query": "kites", "limit": 5}))
        .await;
    assert_eq!(outcome, ToolOutcome::Ok(json!({"hits": 2})));
    assert_eq!(inner.calls().len(), 1);
    assert_eq!(host.specs()[0].description, "Sends it.");
}

#[tokio::test]
async fn a_missing_input_counts_as_an_empty_object() {
    let why = refused(Value::Null).await;
    assert_eq!(why, "`input.query` is missing");
}

#[tokio::test]
async fn wrong_types_unknown_arguments_and_bad_values_are_refused() {
    assert_eq!(
        refused(json!({"query": 7})).await,
        "`input.query` must be a string"
    );
    assert_eq!(
        refused(json!({"query": "a", "path": "/etc/passwd"})).await,
        "`input.path` is not an argument of this tool"
    );
    assert_eq!(
        refused(json!({"query": "a", "limit": 0})).await,
        "`input.limit` is out of range"
    );
    assert_eq!(
        refused(json!({"query": "a", "limit": 1.5})).await,
        "`input.limit` must be a whole number"
    );
    assert_eq!(
        refused(json!({"query": "a", "mode": "c"})).await,
        "`input.mode` is not one of the allowed values"
    );
    assert_eq!(
        refused(json!({"query": "a", "yes": "true"})).await,
        "`input.yes` must be true or false"
    );
    assert_eq!(
        refused(json!({"query": "a", "targets": [{"id": "x"}, {}]})).await,
        "`input.targets[1].id` is missing"
    );
    assert_eq!(refused(json!([1])).await, "the input must be an object");
}

#[test]
fn size_limits_hold_for_strings_lists_and_the_whole_input() {
    let schema = Two(Arc::default()).specs()[0].input_schema.clone();
    let long = "x".repeat(MAX_STRING + 1);
    assert!(check_input(&schema, &json!({"query": long})).is_err_and(|e| e.contains("characters")));
    let many: Vec<Value> = (0..=MAX_ITEMS).map(|_| json!({"id": "x"})).collect();
    assert!(
        check_input(&schema, &json!({"query": "a", "targets": many}))
            .is_err_and(|e| e.contains("items"))
    );
    // Four strings under the string limit still add up to too much.
    let big = "y".repeat(MAX_STRING - 1);
    let loose = json!({"type": "object", "properties": {}});
    let bulk = json!({"a": big, "b": big, "c": big, "d": big});
    assert!(bulk.to_string().len() > MAX_INPUT);
    assert!(check_input(&loose, &bulk).is_err_and(|e| e.contains("KiB")));
}

#[test]
fn nesting_deeper_than_the_limit_is_refused() {
    let mut schema = json!({"type": "string"});
    let mut input = json!("x");
    for _ in 0..12 {
        schema = json!({"type": "array", "items": schema});
        input = json!([input]);
    }
    let schema = json!({"type": "object", "properties": {"a": schema}});
    assert!(check_input(&schema, &json!({"a": input})).is_err_and(|e| e.contains("nested")));
}
