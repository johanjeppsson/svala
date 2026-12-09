//! API contract checks: the committed OpenAPI spec is current, and the API follows the conventions in
//! docs/API.md. These run without ffmpeg or a media library.

use serde_json::Value;

fn spec() -> Value {
    serde_json::from_str(&svala_server::api::openapi_pretty()).unwrap()
}

fn operations(spec: &Value) -> Vec<(String, String, &Value)> {
    let mut out = vec![];
    for (path, item) in spec["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            out.push((method.to_uppercase(), path.clone(), op));
        }
    }
    out
}

#[test]
fn committed_spec_is_up_to_date() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/openapi.json");
    let committed = std::fs::read_to_string(path).unwrap_or_default();
    let generated = svala_server::api::openapi_pretty();
    assert!(
        committed == generated,
        "docs/openapi.json is out of date. Regenerate it with:\n    cargo run -q -- openapi > docs/openapi.json"
    );
}

#[test]
fn every_operation_is_versioned_named_and_documented() {
    let spec = spec();
    let mut ids = std::collections::HashSet::new();
    for (method, path, op) in operations(&spec) {
        assert!(
            path.starts_with("/api/v1/"),
            "{method} {path}: not under /api/v1"
        );
        assert!(
            !path.chars().any(|c| c.is_ascii_uppercase() || c == '_') || path.contains('{'),
            "{method} {path}: paths are lowercase and hyphenated"
        );
        for seg in path.split('/').filter(|s| !s.starts_with('{')) {
            assert!(
                !seg.contains('_') && seg == seg.to_lowercase(),
                "{method} {path}: segment '{seg}' must be lowercase-hyphenated"
            );
        }
        let id = op["operationId"]
            .as_str()
            .unwrap_or_else(|| panic!("{method} {path}: missing operationId"));
        assert!(
            id.chars().next().unwrap().is_ascii_lowercase() && !id.contains('_'),
            "{method} {path}: operationId '{id}' must be lowerCamelCase"
        );
        assert!(ids.insert(id.to_owned()), "duplicate operationId {id}");
        assert!(
            op["summary"].as_str().is_some_and(|s| !s.is_empty()),
            "{method} {path}: missing summary (doc comment)"
        );
        assert!(
            op["tags"].as_array().is_some_and(|t| !t.is_empty()),
            "{method} {path}: missing tag"
        );
    }
}

#[test]
fn every_error_response_is_a_problem() {
    let spec = spec();
    for (method, path, op) in operations(&spec) {
        for (status, resp) in op["responses"].as_object().unwrap() {
            if !status.starts_with('4') && !status.starts_with('5') {
                continue;
            }
            let schema = &resp["content"]["application/problem+json"]["schema"]["$ref"];
            assert_eq!(
                schema, "#/components/schemas/Problem",
                "{method} {path} {status}: error responses must be application/problem+json with the Problem schema"
            );
        }
    }
}

#[test]
fn schemas_use_snake_case_fields_and_readable_names() {
    let spec = spec();
    let snake = |s: &str| {
        s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    for (name, schema) in spec["components"]["schemas"].as_object().unwrap() {
        assert!(
            !name.contains('_'),
            "schema '{name}': use a concrete type name (e.g. SeriesPage), not a generic instantiation"
        );
        assert!(
            schema["description"]
                .as_str()
                .is_some_and(|d| !d.is_empty())
                || schema.get("oneOf").is_some()
                || schema.get("enum").is_some(),
            "schema '{name}': missing description (doc comment)"
        );
        if let Some(props) = schema["properties"].as_object() {
            for field in props.keys() {
                assert!(
                    snake(field) || (name == "Problem" && field == "type"),
                    "{name}.{field}: fields must be snake_case"
                );
            }
        }
        if let Some(values) = schema["enum"].as_array() {
            for v in values {
                let v = v.as_str().unwrap_or_default();
                assert!(snake(v), "{name}: enum value '{v}' must be snake_case");
            }
        }
    }
}

#[test]
fn list_endpoints_return_envelopes() {
    let spec = spec();
    for (method, path, op) in operations(&spec) {
        let id = op["operationId"].as_str().unwrap();
        if !id.starts_with("list") {
            continue;
        }
        let schema_ref = op["responses"]["200"]["content"]["application/json"]["schema"]["$ref"]
            .as_str()
            .unwrap_or_default();
        let name = schema_ref.rsplit('/').next().unwrap();
        let schema = &spec["components"]["schemas"][name];
        assert!(
            schema["properties"]["items"]["type"] == "array"
                && schema["properties"]["total"].is_object(),
            "{method} {path}: list endpoints must return {{ items, total }}"
        );
        let params: Vec<&str> = op["parameters"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["name"].as_str())
            .collect();
        assert!(
            params.contains(&"offset") && params.contains(&"limit"),
            "{method} {path}: list endpoints take offset/limit"
        );
    }
}

/// Operations that work without signing in. Everything else must declare security.
const PUBLIC_OPERATIONS: &[&str] = &[
    "getServerInfo",
    "getOpenApi",
    "setup",
    "listProfiles",
    "signIn",
    // The apps check for updates before anyone signs in.
    "getApps",
    "downloadApp",
];

#[test]
fn every_non_public_operation_requires_auth() {
    let spec = spec();
    let schemes = spec["components"]["securitySchemes"]
        .as_object()
        .expect("security schemes defined");
    assert!(schemes.contains_key("bearer") && schemes.contains_key("cookie"));
    for (method, path, op) in operations(&spec) {
        let id = op["operationId"].as_str().unwrap();
        let secured = op["security"].as_array().is_some_and(|s| !s.is_empty());
        if PUBLIC_OPERATIONS.contains(&id) {
            assert!(
                !secured,
                "{method} {path}: listed as public but declares security"
            );
            continue;
        }
        assert!(
            secured,
            "{method} {path} ({id}): must declare security, or be added to PUBLIC_OPERATIONS"
        );
        assert!(
            op["responses"]["401"].is_object(),
            "{method} {path}: authenticated operations must document 401"
        );
    }
}

#[test]
fn every_ref_resolves() {
    fn walk(v: &serde_json::Value, spec: &serde_json::Value, at: &str) {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(r) = m.get("$ref").and_then(|r| r.as_str()) {
                    let ptr = r.strip_prefix('#').expect("only local refs");
                    assert!(spec.pointer(ptr).is_some(), "{at}: dangling $ref {r}");
                }
                for (k, x) in m {
                    walk(x, spec, &format!("{at}/{k}"));
                }
            }
            serde_json::Value::Array(a) => a
                .iter()
                .enumerate()
                .for_each(|(i, x)| walk(x, spec, &format!("{at}/{i}"))),
            _ => {}
        }
    }
    let spec = spec();
    walk(&spec, &spec, "");
}
