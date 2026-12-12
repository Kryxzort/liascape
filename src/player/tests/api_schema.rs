//! The committed command-API schema (`docs/player/api.schema.json`) is what the Rust types say
//! now (`liascape_player::api::schema`). No GPU, no server: the schema is built from the types.
//!
//! A change to a reply, an event or a property fails this until the file is regenerated:
//! `LIASCAPE_WRITE_API_SCHEMA=1 bash scripts/test-player.sh -E 'test(=api_schema_is_current)'`,
//! then `bash scripts/test-player-api-schema.sh` checks the backend's adapter against it.

use std::path::PathBuf;

use liascape_player::api::schema;

fn committed_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(schema::SCHEMA_PATH)
}

#[test]
fn api_schema_is_current() {
    let want = schema::document_string();
    let path = committed_path();
    if std::env::var("LIASCAPE_WRITE_API_SCHEMA").as_deref() == Ok("1") {
        std::fs::write(&path, &want)
            .unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        return;
    }
    let got = std::fs::read_to_string(&path).unwrap_or_default();
    if got != want {
        let line = got
            .lines()
            .zip(want.lines())
            .position(|(a, b)| a != b)
            .map_or_else(|| got.lines().count().min(want.lines().count()), |i| i)
            + 1;
        panic!(
            "{} is stale (first difference at line {line}): the command API's Rust types changed. \
             Regenerate it with `LIASCAPE_WRITE_API_SCHEMA=1 bash scripts/test-player.sh -E \
             'test(=api_schema_is_current)'`, then run `bash scripts/test-player-api-schema.sh` \
             (the backend's adapter against it) and commit both",
            schema::SCHEMA_PATH
        );
    }
}

/// The document is a JSON Schema 2020-12 whose every `$ref` resolves.
#[test]
fn api_schema_refs_resolve() {
    let doc = schema::document();
    assert_eq!(
        doc["$schema"],
        "https://json-schema.org/draft/2020-12/schema"
    );
    let mut stack = vec![&doc];
    let mut refs = 0;
    while let Some(v) = stack.pop() {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(r) = m.get("$ref").and_then(|r| r.as_str()) {
                    let name = r
                        .strip_prefix("#/$defs/")
                        .unwrap_or_else(|| panic!("a non-local $ref {r}"));
                    assert!(doc["$defs"].get(name).is_some(), "{r} names no definition");
                    refs += 1;
                }
                stack.extend(m.values());
            }
            serde_json::Value::Array(a) => stack.extend(a.iter()),
            _ => {}
        }
    }
    assert!(refs > 10, "only {refs} $refs: the document lost its definitions");
}
