//! Keeps `Manifest::validate` as strict as `spec/manifest.schema.json`.
//!
//! The test breaks a valid manifest in every way the schema forbids, one value at a time. A rule
//! added to the schema is therefore tested without changing this file.

#![allow(clippy::unwrap_used, reason = "a failed helper should fail the test")]

use std::fs;
use std::path::Path;

use serde_json::{Value, json};
use tapetiles_core::manifest::Manifest;

/// Texts that break each pattern in the schema.
const PATTERNS: [(&str, &[&str]); 3] = [
    (
        "^[0-9a-f]{64}$",
        &[
            "",
            "0123456789abcdef",
            "0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef",
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdefg",
        ],
    ),
    ("^[1-9][0-9]*[smhd]$", &["", "m", "01m", "+1m", "1M", "1m "]),
    (
        "^(trades|bars/[1-9][0-9]*[smhd]|bins/1m)/([0-9]{4}-[0-9]{2}|[0-9]{4}|all)-[0-9]{3,}-[0-9a-f]{16}\\.parquet$",
        &[
            "",
            "../secret",
            "2024-01-000-0123456789abcdef.parquet",
            "ticks/2024-01-000-0123456789abcdef.parquet",
            "trades/2024-1-000-0123456789abcdef.parquet",
            "trades/2024-01-00-0123456789abcdef.parquet",
            "trades/2024-01-000-0123456789ABCDEF.parquet",
            "trades/2024-01-000-0123456789abcdef.parquet/",
        ],
    ),
];

fn spec(path: &str) -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec")
        .join(path);
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn is_accepted(manifest: &Value) -> bool {
    serde_json::from_value(manifest.clone())
        .is_ok_and(|manifest: Manifest| manifest.validate().is_ok())
}

fn type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_f64() => "number",
        Value::Number(_) => "integer",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Lists replacements for `value` that the schema forbids, each with its place and reason.
fn violations(root: &Value, schema: &Value, value: &Value, at: &str) -> Vec<(String, Value)> {
    let mut found = Vec::new();
    for (keyword, rule) in schema.as_object().unwrap() {
        let mut add = |bad: Value| found.push((format!("{at}: {keyword} against {bad}"), bad));
        match keyword.as_str() {
            "$schema" | "$defs" | "title" => {}
            "$ref" => {
                let target = rule.as_str().unwrap().strip_prefix('#').unwrap();
                found.extend(violations(root, root.pointer(target).unwrap(), value, at));
            }
            "oneOf" => {
                let options = rule.as_array().unwrap();
                assert_eq!(options[0], json!({ "type": "null" }), "{at}");
                assert_eq!(options.len(), 2, "{at}");
                // Null is allowed here, although the second option alone forbids it.
                let other = violations(root, &options[1], value, at);
                found.extend(other.into_iter().filter(|(_, bad)| !bad.is_null()));
            }
            "type" => {
                let allowed = |kind: &str| {
                    *rule == kind
                        || rule
                            .as_array()
                            .is_some_and(|kinds| kinds.contains(&kind.into()))
                };
                [
                    json!(null),
                    json!(true),
                    json!(1),
                    json!(1.5),
                    json!("1"),
                    json!([]),
                    json!({}),
                ]
                .into_iter()
                .filter(|sample| !allowed(type_of(sample)))
                .for_each(add);
            }
            "const" | "enum" => [json!("other"), json!(0), json!(null)]
                .into_iter()
                .for_each(add),
            "minimum" => add((rule.as_i64().unwrap() - 1).into()),
            "maximum" => add((rule.as_i64().unwrap() + 1).into()),
            "minLength" | "minItems" => {
                assert_eq!(*rule, 1, "{at}");
                add(if value.is_array() {
                    json!([])
                } else {
                    json!("")
                });
            }
            "pattern" => {
                let (_, bad) = PATTERNS
                    .iter()
                    .find(|(pattern, _)| rule == pattern)
                    .unwrap_or_else(|| panic!("add texts that break the pattern {rule}"));
                bad.iter().for_each(|&text| add(text.into()));
            }
            "required" => {
                for key in rule.as_array().unwrap() {
                    let mut bad = value.clone();
                    let removed = bad.as_object_mut().unwrap().remove(key.as_str().unwrap());
                    assert!(removed.is_some(), "the valid manifest has no {at}.{key}");
                    found.push((format!("{at} without {key}"), bad));
                }
            }
            "properties" => {
                for (key, schema) in rule.as_object().unwrap() {
                    for (what, bad) in violations(root, schema, &value[key], &format!("{at}.{key}"))
                    {
                        let mut parent = value.clone();
                        parent[key] = bad;
                        found.push((what, parent));
                    }
                }
            }
            "items" => {
                assert!(
                    !value[0].is_null(),
                    "the valid manifest has nothing in {at}"
                );
                for (what, bad) in violations(root, rule, &value[0], &format!("{at}[0]")) {
                    let mut parent = value.clone();
                    parent[0] = bad;
                    found.push((what, parent));
                }
            }
            other => panic!("this test does not know the keyword {other} at {at}"),
        }
    }
    found
}

#[test]
fn everything_the_schema_forbids_is_refused() {
    let mut manifest = spec("fixtures/synthetic/manifest.json");
    manifest["source"]["inputs"] =
        json!([{ "name": "a.csv", "sha256": "0".repeat(64), "bytes": 1 }]);
    assert!(is_accepted(&manifest));

    let schema = spec("manifest.schema.json");
    let violations = violations(&schema, &schema, &manifest, "manifest");
    let accepted: Vec<&String> = violations
        .iter()
        .filter(|(_, bad)| is_accepted(bad))
        .map(|(what, _)| what)
        .collect();
    assert!(violations.len() > 300, "only {} cases", violations.len());
    assert!(
        accepted.is_empty(),
        "accepted although forbidden: {accepted:#?}"
    );
}
