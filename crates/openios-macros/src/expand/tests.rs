//! Expansion tests on models shaped like real apps (written for these tests).

use super::*;
use crate::protocol::{Attached, Freestanding};
use serde_json::json;

fn syntax(source: &str, offset: usize) -> serde_json::Value {
    json!({"kind": "declaration", "source": source,
           "location": {"fileName": "App.swift", "offset": offset}})
}

fn attached(type_name: &str, role: &str, attribute: &str, decl: &str) -> Attached {
    serde_json::from_value(json!({
        "macro": {"moduleName": "SwiftDataMacros", "name": "X", "typeName": type_name},
        "macroRole": role,
        "attributeSyntax": syntax(attribute, 10),
        "declSyntax": syntax(decl, 1000),
    }))
    .expect("request")
}

fn model(role: &str, decl: &str) -> Expansion {
    super::attached(&attached("PersistentModelMacro", role, "@Model", decl))
}

fn source(e: &Expansion) -> &str {
    e.expanded_source.as_deref().expect("expanded")
}

const SCRIPT: &str = r#"
@Model
public final class Script {
    // The title.
    var title: String = ""
    var body: String = "} // not code"
    var createdAt: Date = Date()
    var deletedAt: Date?
    var duration: TimeInterval = 0
    @Relationship(deleteRule: .cascade, inverse: \Take.script)
    var takes: [Take]? = []
    var script: Script?
    @Transient var cache = [String: Int]()
    var wordCount: Int {
        body.split(separator: " ").count
    }
    static let limit = 3
    func rename(_ title: String) { self.title = title }
    init(title: String) { self.title = title }
}
"#;

#[test]
fn a_model_gets_metadata_for_each_stored_property_in_order() {
    let e = model("member", SCRIPT);
    let text = source(&e);
    let names: Vec<&str> = text
        .lines()
        .filter_map(|l| l.split("name: \"").nth(1)?.split('"').next())
        .collect();
    assert_eq!(
        names,
        [
            "title",
            "body",
            "createdAt",
            "deletedAt",
            "duration",
            "takes",
            "script"
        ]
    );
    assert!(text.contains("defaultValue: (Date()) as Date, metadata: nil"));
    assert!(text.contains("name: \"deletedAt\", keypath: \\Script.deletedAt, defaultValue: nil"));
    assert!(text.contains("defaultValue: (0) as TimeInterval"));
    assert!(text.contains(
        "defaultValue: ([]) as [Take]?, metadata: SwiftData.Schema.Relationship(deleteRule: .cascade, inverse: \\Take.script)"
    ));
    assert!(text.contains("public var persistentBackingData"));
    assert!(text.contains("public static var schemaMetadata"));
    assert!(text.contains("public required init(backingData"));
    assert!(text
        .contains("enum Key { case title, body, createdAt, deletedAt, duration, takes, script }"));
    assert!(!text.contains("cache") && !text.contains("wordCount") && !text.contains("limit"));
    assert!(e.diagnostics.is_empty());
}

#[test]
fn a_model_without_stored_properties_still_expands() {
    let e = model("member", "@Model final class Empty { func f() {} }");
    let text = source(&e);
    assert!(text.contains("return []") && text.contains("enum Key {}"));
}

#[test]
fn member_attributes_pick_out_stored_properties() {
    let tag = |decl: &str| source(&model("memberAttribute", decl)).to_string();
    assert_eq!(tag("\n    var a: Int = 1"), "@_PersistedProperty");
    assert_eq!(
        tag("\n    @Attribute(.unique) var a = 1"),
        "@_PersistedProperty"
    );
    assert_eq!(tag("\n    var a: Int { 1 }"), "");
    assert_eq!(tag("\n    static var shared = S()"), "");
    assert_eq!(tag("\n    @Transient var a = 1"), "");
    assert_eq!(tag("\n    func f() {}"), "");
    assert_eq!(tag("\n    init() {}"), "");
}

#[test]
fn the_extension_names_only_the_asked_for_conformances() {
    let mut req = attached("PersistentModelMacro", "extension", "@Model", "class A {}");
    req.extended_type_syntax = Some(Syntax {
        source: "A".into(),
        ..Syntax::default()
    });
    req.conformance_list_syntax = Some(Syntax {
        source: "struct Placeholder: Observable, PersistentModel, Sendable {}".into(),
        ..Syntax::default()
    });
    let e = super::attached(&req);
    assert_eq!(
        source(&e),
        "extension A: SwiftData.PersistentModel {}\n\nextension A: Observation.Observable {}"
    );
    req.conformance_list_syntax = Some(Syntax {
        source: "struct Placeholder: Observable {}".into(),
        ..Syntax::default()
    });
    let e = super::attached(&req);
    assert_eq!(source(&e), "extension A: Observation.Observable {}");
    assert_eq!(e.diagnostics.len(), 1);
    assert_eq!(e.diagnostics[0].severity, Severity::Warning);
}

#[test]
fn a_persisted_property_gets_accessors_and_a_peer() {
    let req = attached(
        "PersistedPropertyMacro",
        "accessor",
        "@_PersistedProperty",
        "\n    var title: String = \"\"",
    );
    let e = super::attached(&req);
    let text = source(&e);
    assert!(text.contains("_ = _SwiftDataNoType.Key.title"));
    assert!(text.contains("setValue(forKey: \\.title, to: initialValue)"));
    assert!(text.contains("withMutation(of: self, keyPath: \\.title)"));
    let peer = super::attached(&attached(
        "PersistedPropertyMacro",
        "peer",
        "@_PersistedProperty",
        "\n    var title: String = \"\"",
    ));
    assert_eq!(
        source(&peer),
        "@Transient private var _title: _SwiftDataNoType"
    );
}

fn query(decl: &str, attribute: &str, role: &str) -> Expansion {
    super::attached(&attached("QueryMacro", role, attribute, decl))
}

#[test]
fn query_keeps_its_arguments_and_the_element_type() {
    let decl = "\n    @Query(filter: #Predicate<Take> { $0.deletedAt == nil }, sort: \\Take.createdAt) private var takes: Array<Take>";
    let attribute =
        "\n    @Query(filter: #Predicate<Take> { $0.deletedAt == nil }, sort: \\Take.createdAt) ";
    assert_eq!(
        source(&query(decl, attribute, "peer")),
        "private var _takes: SwiftData.Query<Take, [Take]> = .init(filter: #Predicate<Take> { $0.deletedAt == nil }, sort: \\Take.createdAt)"
    );
    let bare = query("\n    @Query var all: [Take]", "\n    @Query ", "peer");
    assert_eq!(
        source(&bare),
        "private var _all: SwiftData.Query<Take, [Take]> = .init()"
    );
    let accessor = query("\n    @Query var all: [Take]", "\n    @Query ", "accessor");
    assert!(source(&accessor).contains("_all.wrappedValue"));
}

#[test]
fn unsupported_forms_are_errors_at_the_offending_token() {
    let text = "\n@Model\nfinal class A {\n    let id = 1\n    lazy var x = 2\n    var y = 3 { didSet {} }\n    var a = 1, b = 2\n    #Unique<A>([\\.y])\n}";
    let e = model("member", text);
    assert!(e.expanded_source.is_none());
    let found: Vec<(usize, &str)> = e
        .diagnostics
        .iter()
        .map(|d| (d.position.offset - 1000, d.message.as_str()))
        .collect();
    assert_eq!(found.len(), 5, "{found:?}");
    assert!(found.iter().all(|(_, m)| m.starts_with("OpenIOS:")));
    for ((offset, _), word) in found.iter().zip(["let", "lazy", "didSet", ",", "#"]) {
        assert_eq!(&text[*offset..*offset + word.len()], word);
    }
    assert!(e.diagnostics.iter().all(|d| d.severity == Severity::Error));
    assert_eq!(e.diagnostics[0].position.file_name, "App.swift");
}

#[test]
fn structs_and_unknown_macros_are_refused_not_ignored() {
    let e = model("member", "@Model struct S { var a = 1 }");
    assert!(e.expanded_source.is_none());
    assert!(e.diagnostics[0].message.contains("class"));
    let e = super::attached(&attached(
        "PersistentModelActorMacro",
        "extension",
        "@ModelActor",
        "actor A {}",
    ));
    assert!(e.expanded_source.is_none());
    assert!(e.diagnostics[0]
        .message
        .contains("PersistentModelActorMacro"));
    let e = query("\n    @Query var d: [String: Int]", "\n    @Query ", "peer");
    assert!(e.diagnostics[0].message.contains("array"));
    let e = super::attached(&attached("QueryMacro", "member", "@Query", "var a: [A]"));
    assert!(e.expanded_source.is_none());
}

#[test]
fn freestanding_macros_are_refused() {
    let req: Freestanding = serde_json::from_value(json!({
        "macro": {"moduleName": "SwiftDataMacros", "name": "Unique", "typeName": "UniqueConstraintsMacro"},
        "macroRole": "declaration",
        "syntax": syntax("#Unique<A>([\\.x])", 50),
    }))
    .expect("request");
    let e = freestanding(&req);
    assert!(e.expanded_source.is_none());
    assert!(e.diagnostics[0].message.contains("#Unique"));
    assert_eq!(e.diagnostics[0].position.offset, 50);
}
