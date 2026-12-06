//! Talks to the plugin executable the way the Swift compiler does, with
//! messages captured from Swift 6.4.3 (paths and build settings removed).

use std::io::Write;
use std::process::{Command, Stdio};

fn fixture(name: &str) -> String {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect("fixture")
}

/// Sends every message in one session; returns the replies.
fn session(messages: &[String]) -> Vec<serde_json::Value> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_openios-macros"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the plugin");
    let mut stdin = child.stdin.take().expect("stdin");
    for message in messages {
        stdin
            .write_all(&(message.len() as u64).to_le_bytes())
            .expect("write");
        stdin.write_all(message.as_bytes()).expect("write");
    }
    drop(stdin);
    let output = child.wait_with_output().expect("finish");
    assert!(output.status.success(), "exit {:?}", output.status);
    let mut replies = Vec::new();
    let mut rest = &output.stdout[..];
    while !rest.is_empty() {
        let len = u64::from_le_bytes(rest[..8].try_into().expect("header")) as usize;
        replies.push(serde_json::from_slice(&rest[8..8 + len]).expect("JSON reply"));
        rest = &rest[8 + len..];
    }
    replies
}

fn expand(name: &str) -> serde_json::Value {
    let replies = session(&[fixture(name)]);
    assert_eq!(replies.len(), 1);
    replies[0]["expandMacroResult"].clone()
}

fn source(result: &serde_json::Value) -> &str {
    result["expandedSource"].as_str().expect("expandedSource")
}

#[test]
fn answers_the_capability_handshake() {
    let replies = session(&[fixture("capability")]);
    let capability = &replies[0]["getCapabilityResult"]["capability"];
    assert_eq!(capability["protocolVersion"], 7);
    assert_eq!(capability["features"], serde_json::json!([]));
}

#[test]
fn expands_the_members_of_a_model_exactly() {
    let result = expand("PersistentModelMacro-member");
    assert_eq!(result["diagnostics"], serde_json::json!([]));
    let path = format!(
        "{}/tests/fixtures/model-members.swift",
        env!("CARGO_MANIFEST_DIR")
    );
    if std::env::var_os("OPENIOS_BLESS").is_some() {
        std::fs::write(&path, source(&result)).expect("bless");
    }
    let expected = std::fs::read_to_string(&path).expect("snapshot");
    assert_eq!(source(&result), expected.replace("\r\n", "\n"));
}

#[test]
fn tags_only_stored_properties() {
    assert_eq!(
        source(&expand("memberAttribute-var")),
        "@_PersistedProperty"
    );
    assert_eq!(
        source(&expand("memberAttribute-attribute")),
        "@_PersistedProperty"
    );
    assert_eq!(source(&expand("memberAttribute-init")), "");
}

#[test]
fn adds_the_conformances_but_never_sendable() {
    let result = expand("PersistentModelMacro-extension");
    assert_eq!(
        source(&result),
        "extension Item: SwiftData.PersistentModel {}\n\nextension Item: Observation.Observable {}"
    );
}

#[test]
fn property_macros_write_the_accessors_and_the_backing_peer() {
    let accessor = expand("PersistedPropertyMacro-accessor");
    let text = source(&accessor);
    assert!(text.starts_with("{\n") && text.ends_with("\n}"), "{text}");
    for part in ["init(initialValue)", "get {", "set {", "initializes: _item"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    let peer = expand("PersistedPropertyMacro-peer");
    assert_eq!(
        source(&peer),
        "@Transient private var _title: _SwiftDataNoType"
    );
}

#[test]
fn marker_macros_expand_to_nothing() {
    let result = expand("AttributePropertyMacro-peer");
    assert_eq!(source(&result), "");
    assert_eq!(result["diagnostics"], serde_json::json!([]));
}

#[test]
fn query_expands_to_an_accessor_and_a_stored_query() {
    let accessor = expand("QueryMacro-accessor");
    assert_eq!(
        source(&accessor),
        "{\n    get {\n        _items.wrappedValue\n    }\n}"
    );
    let peer = expand("QueryMacro-peer");
    assert_eq!(
        source(&peer),
        "private var _items: SwiftData.Query<Item, [Item]> = .init(sort: \\Item.title, order: .reverse)"
    );
}

#[test]
fn an_unsupported_form_is_an_error_at_the_right_byte() {
    let mut message: serde_json::Value =
        serde_json::from_str(&fixture("PersistentModelMacro-member")).expect("fixture");
    let decl = &mut message["expandAttachedMacro"]["declSyntax"];
    let text = "\n\n@Model\nfinal class Item {\n    let id = 1\n}";
    decl["source"] = text.into();
    decl["location"]["offset"] = 100.into();
    let replies = session(&[message.to_string()]);
    let result = &replies[0]["expandMacroResult"];
    assert!(result.get("expandedSource").is_none());
    let diagnostic = &result["diagnostics"][0];
    assert_eq!(diagnostic["severity"], "error");
    assert!(diagnostic["message"]
        .as_str()
        .unwrap()
        .starts_with("OpenIOS:"));
    let at = text.find("let").unwrap() + 100;
    assert_eq!(diagnostic["position"]["offset"], at);
    assert_eq!(diagnostic["position"]["fileName"], "Sources/Item.swift");
    for key in ["highlights", "notes", "fixIts"] {
        assert_eq!(diagnostic[key], serde_json::json!([]), "{key}");
    }
}

#[test]
fn unknown_messages_end_the_session() {
    let output = Command::new(env!("CARGO_BIN_EXE_openios-macros"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            let body = br#"{"somethingNew":{}}"#;
            let mut stdin = child.stdin.take().expect("stdin");
            stdin.write_all(&(body.len() as u64).to_le_bytes())?;
            stdin.write_all(body)?;
            drop(stdin);
            child.wait_with_output()
        })
        .expect("run");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("somethingNew"));
}
