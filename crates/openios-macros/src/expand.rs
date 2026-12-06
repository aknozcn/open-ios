//! The SwiftData macro expansions. The shape follows what Apple's public
//! interface requires of a `PersistentModel`; see the design memo.

use crate::protocol::{Attached, Diagnostic, Expansion, Freestanding, Severity, Syntax};
use crate::syntax::{
    array_element, attributes_of, classify, parse_class, parse_var, words, Class, Member, Problem,
    Property, Source,
};

/// Collects problems with their position in the user's file.
struct Report<'a> {
    syntax: &'a Syntax,
    list: Vec<Diagnostic>,
}

impl<'a> Report<'a> {
    fn new(syntax: &'a Syntax) -> Self {
        Report {
            syntax,
            list: Vec::new(),
        }
    }

    fn add(&mut self, severity: Severity, p: Problem) {
        self.list.push(Diagnostic::new(
            severity,
            p.message,
            &self.syntax.location.file_name,
            self.syntax.location.offset + p.offset,
        ));
    }

    fn error(&mut self, p: Problem) {
        self.add(Severity::Error, p);
    }

    fn has_error(&self) -> bool {
        self.list.iter().any(|d| d.severity == Severity::Error)
    }

    fn finish(self, source: String) -> Expansion {
        if self.has_error() {
            Expansion::failed(self.list)
        } else {
            Expansion {
                expanded_source: Some(source),
                diagnostics: self.list,
            }
        }
    }
}

fn unsupported(syntax: &Syntax, message: String) -> Expansion {
    let mut report = Report::new(syntax);
    report.error(Problem {
        offset: 0,
        message: format!("OpenIOS: {message}"),
    });
    report.finish(String::new())
}

pub fn attached(req: &Attached) -> Expansion {
    let name = req.macro_ref.type_name.as_str();
    let role = req.macro_role.as_str();
    // A panic must reach the compiler as a diagnostic, not a dead plugin.
    let run = std::panic::catch_unwind(|| match (name, role) {
        ("PersistentModelMacro", "member") => model_members(req),
        ("PersistentModelMacro", "memberAttribute") => model_member_attribute(req),
        ("PersistentModelMacro", "extension") => model_extension(req),
        ("PersistedPropertyMacro", "accessor") => persisted_accessor(req),
        ("PersistedPropertyMacro", "peer") => persisted_peer(req),
        (
            "AttributePropertyMacro" | "RelationshipPropertyMacro" | "TransientPropertyMacro",
            "peer",
        ) => Expansion::ok(String::new()),
        ("QueryMacro", "accessor") => query(req, true),
        ("QueryMacro", "peer") => query(req, false),
        _ => unsupported(
            &req.attribute_syntax,
            format!("the macro {name} in the role '{role}' is not supported yet"),
        ),
    });
    run.unwrap_or_else(|_| {
        unsupported(
            &req.decl_syntax,
            "internal error in the macro plugin".into(),
        )
    })
}

pub fn freestanding(req: &Freestanding) -> Expansion {
    let name = &req.macro_ref.type_name;
    let what = match name.as_str() {
        "UniqueConstraintsMacro" => "#Unique".to_string(),
        "IndexMacro" => "#Index".to_string(),
        other => format!("the macro {other}"),
    };
    unsupported(&req.syntax, format!("{what} is not supported yet"))
}

fn model_members(req: &Attached) -> Expansion {
    let decl = &req.decl_syntax;
    let mut report = Report::new(decl);
    let src = Source::new(&decl.source);
    let class = match parse_class(&src) {
        Ok(c) => c,
        Err(p) => {
            report.error(p);
            return report.finish(String::new());
        }
    };
    let (from, to) = class.body;
    let mut props = Vec::new();
    for (a, b) in src.members(from, to) {
        match classify(&src, a, b) {
            Member::Persisted(p) => props.push(p),
            Member::Skip => {}
            Member::Unsupported(p) => report.error(p),
        }
    }
    report.finish(model_source(&class, &props))
}

/// The members `@Model` adds to the class.
fn model_source(class: &Class, props: &[Property]) -> String {
    let t = &class.name;
    let acc = class.access;
    let backing = format!("any SwiftData.BackingData<{t}>");
    let metadata: Vec<String> = props
        .iter()
        .map(|p| {
            format!(
                "        SwiftData.Schema.PropertyMetadata(name: \"{n}\", keypath: \\{t}.{n}, defaultValue: {d}, metadata: {m})",
                n = p.name,
                d = p.default_value(),
                m = p.meta
            )
        })
        .collect();
    let schema = if metadata.is_empty() {
        "[]".to_string()
    } else {
        format!("[\n{}\n    ]", metadata.join(",\n"))
    };
    let resets: String = props
        .iter()
        .map(|p| format!("    _{} = _SwiftDataNoType()\n", p.name))
        .collect();
    let keys = if props.is_empty() {
        "enum Key {}".to_string()
    } else {
        let cases: Vec<&str> = props.iter().map(|p| p.name.as_str()).collect();
        format!("enum Key {{ case {} }}", cases.join(", "))
    };
    let parts = [
        format!("@Transient private var _$backingData: {backing} = {t}.createBackingData()"),
        format!(
            "{acc}var persistentBackingData: {backing} {{\n    get {{ _$backingData }}\n    set {{ _$backingData = newValue }}\n}}"
        ),
        format!(
            "{acc}static var schemaMetadata: [SwiftData.Schema.PropertyMetadata] {{\n    return {schema}\n}}"
        ),
        format!(
            "{acc}required init(backingData: {backing}) {{\n{resets}    self.persistentBackingData = backingData\n}}"
        ),
        "@Transient private let _$observationRegistrar = Observation.ObservationRegistrar()"
            .to_string(),
        format!("struct _SwiftDataNoType {{\n    {keys}\n}}"),
    ];
    parts.join("\n\n")
}

fn model_member_attribute(req: &Attached) -> Expansion {
    let src = Source::new(&req.decl_syntax.source);
    // Problems are reported once, by the member role.
    match classify(&src, 0, src.tokens.len()) {
        Member::Persisted(_) => Expansion::ok("@_PersistedProperty".to_string()),
        _ => Expansion::ok(String::new()),
    }
}

fn model_extension(req: &Attached) -> Expansion {
    let mut report = Report::new(&req.decl_syntax);
    let Some(target) = req.extended_type_syntax.as_ref().map(|s| s.source.trim()) else {
        return unsupported(
            &req.decl_syntax,
            "the extension has no extended type".into(),
        );
    };
    let listed = req
        .conformance_list_syntax
        .as_ref()
        .map(|s| words(&s.source))
        .unwrap_or_default();
    if !listed.iter().any(|w| w == "PersistentModel") {
        report.add(
            Severity::Warning,
            Problem {
                offset: 0,
                message: "OpenIOS: @Model asked for no PersistentModel conformance".into(),
            },
        );
    }
    // Sendable is left out: SwiftData marks that conformance unavailable.
    let decls: Vec<String> = [
        ("PersistentModel", "SwiftData.PersistentModel"),
        ("Observable", "Observation.Observable"),
    ]
    .iter()
    .filter(|(short, _)| listed.iter().any(|w| w == short))
    .map(|(_, full)| format!("extension {target}: {full} {{}}"))
    .collect();
    report.finish(decls.join("\n\n"))
}

fn property_of(req: &Attached) -> Result<Property, Expansion> {
    let src = Source::new(&req.decl_syntax.source);
    match classify(&src, 0, src.tokens.len()) {
        Member::Persisted(p) => Ok(p),
        Member::Unsupported(p) => {
            let mut report = Report::new(&req.decl_syntax);
            report.error(p);
            Err(report.finish(String::new()))
        }
        Member::Skip => Err(unsupported(
            &req.decl_syntax,
            "@_PersistedProperty needs a stored 'var' property".into(),
        )),
    }
}

fn persisted_accessor(req: &Attached) -> Expansion {
    let p = match property_of(req) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let n = &p.name;
    Expansion::ok(format!(
        "{{\n    @storageRestrictions(accesses: _$backingData, initializes: _{n})\n    init(initialValue) {{\n        _ = _SwiftDataNoType.Key.{n}\n        _$backingData.setValue(forKey: \\.{n}, to: initialValue)\n        _{n} = _SwiftDataNoType()\n    }}\n    get {{\n        _$observationRegistrar.access(self, keyPath: \\.{n})\n        return self.getValue(forKey: \\.{n})\n    }}\n    set {{\n        _$observationRegistrar.withMutation(of: self, keyPath: \\.{n}) {{\n            self.setValue(forKey: \\.{n}, to: newValue)\n        }}\n    }}\n}}"
    ))
}

fn persisted_peer(req: &Attached) -> Expansion {
    match property_of(req) {
        Ok(p) => Expansion::ok(format!(
            "@Transient private var _{}: _SwiftDataNoType",
            p.name
        )),
        Err(e) => e,
    }
}

/// `@Query(args) var items: [E]`.
fn query(req: &Attached, accessor: bool) -> Expansion {
    let mut report = Report::new(&req.decl_syntax);
    let src = Source::new(&req.decl_syntax.source);
    let var = match parse_var(&src) {
        Ok(v) => v,
        Err(p) => {
            report.error(p);
            return report.finish(String::new());
        }
    };
    let element = var.ty.as_deref().and_then(array_element);
    let Some(element) = element else {
        report.error(Problem {
            offset: var.ty_offset,
            message: "OpenIOS: @Query supports only an array type such as [Item]".into(),
        });
        return report.finish(String::new());
    };
    let n = &var.name;
    if accessor {
        return Expansion::ok(format!(
            "{{\n    get {{\n        _{n}.wrappedValue\n    }}\n}}"
        ));
    }
    let args = attributes_of(&req.attribute_syntax.source)
        .iter()
        .find(|a| a.base() == "Query")
        .and_then(|a| a.args.clone())
        .unwrap_or_default();
    Expansion::ok(format!(
        "private var _{n}: SwiftData.Query<{element}, [{element}]> = .init({args})"
    ))
}

#[cfg(test)]
mod tests;
