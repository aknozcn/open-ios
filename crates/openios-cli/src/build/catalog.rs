//! String catalogs (`.xcstrings`) compiled like Xcode's `xcstringstool compile`:
//! one `<language>.lproj/<Table>.strings` per language, and a
//! `<Table>.stringsdict` for entries with plural or device variations and for
//! substitutions.
//!
//! Which entries ship (from Xcode's public documentation; not checked against
//! a real Xcode build):
//! - a translation in state `translated` or `needs_review`, or with no state;
//!   state `new` is not shipped, so the app falls back to the development
//!   language at run time;
//! - the source language ships every state, and a key without a source
//!   localization ships as `"key" = "key"`;
//! - `shouldTranslate: false` keys ship in the source language only;
//! - stale keys still ship, as they are still in the catalog.
//!
//! `.strings` files are written as binary property lists, which is what
//! Xcode's copy step produces by default; `.stringsdict` as XML.

use std::collections::BTreeMap;

use plist::{Dictionary, Value as Plist};
use serde_json::Value;

/// The files of one compiled catalog.
#[derive(Debug, Default)]
pub struct Compiled {
    /// `(path in the app, bytes)`.
    pub files: Vec<(String, Vec<u8>)>,
    /// What was left out, and why.
    pub notes: Vec<String>,
}

enum Entry {
    Text(String),
    Table(Dictionary),
}

const PLURAL_CASES: [&str; 6] = ["zero", "one", "two", "few", "many", "other"];

/// A language code that can name an `.lproj` folder.
fn valid_language(code: &str) -> bool {
    !code.is_empty()
        && code
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The folder of a language in the app: `pt-BR` is `pt-BR.lproj`.
pub fn lproj(language: &str) -> String {
    format!("{language}.lproj")
}

/// The text and state of a `stringUnit`.
fn unit(node: &Value) -> Option<(&str, Option<&str>)> {
    let unit = node.get("stringUnit")?;
    let state = unit.get("state").and_then(Value::as_str);
    Some((unit.get("value")?.as_str()?, state))
}

fn shipped(state: Option<&str>, source: bool) -> bool {
    source || matches!(state, None | Some("translated" | "needs_review"))
}

/// The type of the first format specifier of `text`: `lld` for `%lld`, `@`
/// for `%@`. `%%` and `%#@name@` are not specifiers.
fn value_type(text: &str) -> Option<String> {
    let mut rest = text;
    while let Some(at) = rest.find('%') {
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('%') {
            rest = after;
        } else if let Some(after) = rest.strip_prefix("#@") {
            rest = after.split_once('@').map_or("", |(_, tail)| tail);
        } else {
            let skip = |c: char| c.is_ascii_digit() || "$-+ #0'.".contains(c);
            let tail = rest.trim_start_matches(skip);
            let modifiers = tail.chars().take_while(|c| "hlqLztj".contains(*c));
            let modifiers: String = modifiers.collect();
            let conversion = tail[modifiers.len()..].chars().next()?;
            return Some(format!("{modifiers}{conversion}"));
        }
    }
    None
}

/// The variants of one variation, as `(case, text)`, with the ones that do not
/// ship left out.
fn variants(
    node: &Value,
    source: bool,
    cases: Option<&[&str]>,
) -> Result<Vec<(String, String)>, String> {
    let all = node.as_object().ok_or("a variation is not an object")?;
    let mut found = Vec::new();
    for (case, variant) in all {
        if variant.get("variations").is_some() {
            return Err("variations inside variations are not supported".to_string());
        }
        if cases.is_some_and(|known| !known.contains(&case.as_str())) {
            return Err(format!("'{case}' is not a plural case"));
        }
        if let Some((text, state)) = unit(variant) {
            if shipped(state, source) {
                found.push((case.clone(), text.to_string()));
            }
        }
    }
    if !found.is_empty() && !found.iter().any(|(case, _)| case == "other") {
        return Err("a variation without 'other' cannot be a stringsdict rule".to_string());
    }
    Ok(found)
}

fn rule(kind: &str, value_type: Option<&str>, found: Vec<(String, String)>) -> Plist {
    let mut rule = Dictionary::new();
    rule.insert(
        "NSStringFormatSpecTypeKey".into(),
        Plist::String(kind.into()),
    );
    if let Some(value_type) = value_type {
        let value = Plist::String(value_type.into());
        rule.insert("NSStringFormatValueTypeKey".into(), value);
    }
    for (case, text) in found {
        rule.insert(case, Plist::String(text));
    }
    Plist::Dictionary(rule)
}

fn table(format: &str, name: &str, rule: Plist) -> Entry {
    let mut table = Dictionary::new();
    table.insert(
        "NSStringLocalizedFormatKey".into(),
        Plist::String(format.into()),
    );
    table.insert(name.into(), rule);
    Entry::Table(table)
}

fn variation_entry(
    key: &str,
    variations: &serde_json::Map<String, Value>,
    source: bool,
) -> Result<Option<Entry>, String> {
    let kinds: Vec<&str> = variations.keys().map(String::as_str).collect();
    match kinds.as_slice() {
        ["plural"] => {
            let found = variants(&variations["plural"], source, Some(&PLURAL_CASES))?;
            let Some((_, other)) = found.iter().find(|(case, _)| case == "other") else {
                return Ok(None);
            };
            let kind = value_type(other)
                .or_else(|| value_type(key))
                .unwrap_or_else(|| "lld".to_string());
            if kind == "@" {
                return Err("plural variations of a string whose first argument is an object (%@) are not supported".to_string());
            }
            let rule = rule("NSStringPluralRuleType", Some(&kind), found);
            Ok(Some(table("%#@arg1@", "arg1", rule)))
        }
        ["device"] => {
            let found = variants(&variations["device"], source, None)?;
            if found.is_empty() {
                return Ok(None);
            }
            let rule = rule("NSStringDeviceSpecificRuleType", None, found);
            Ok(Some(table("%#@device@", "device", rule)))
        }
        _ => Err(format!(
            "variations {kinds:?} are not supported; only a single 'plural' or 'device'"
        )),
    }
}

fn substitution_entry(
    format: &str,
    substitutions: &serde_json::Map<String, Value>,
    source: bool,
) -> Result<Option<Entry>, String> {
    let mut entry = Dictionary::new();
    entry.insert(
        "NSStringLocalizedFormatKey".into(),
        Plist::String(format.into()),
    );
    for (name, substitution) in substitutions {
        let plural = substitution.get("variations").and_then(|v| v.get("plural"));
        let Some(plural) = plural else {
            return Err(format!("substitution '{name}' has no plural variations"));
        };
        let found = variants(plural, source, Some(&PLURAL_CASES))?;
        if found.is_empty() {
            return Ok(None);
        }
        let kind = substitution
            .get("formatSpecifier")
            .and_then(Value::as_str)
            .unwrap_or("lld");
        entry.insert(
            name.clone(),
            rule("NSStringPluralRuleType", Some(kind), found),
        );
    }
    Ok(Some(Entry::Table(entry)))
}

/// The entry of one localization, or `None` if it does not ship.
fn entry(key: &str, loc: &Value, source: bool) -> Result<Option<Entry>, String> {
    if let Some(variations) = loc.get("variations").and_then(Value::as_object) {
        return variation_entry(key, variations, source);
    }
    let Some((text, state)) = unit(loc) else {
        return Ok(None);
    };
    if !shipped(state, source) {
        return Ok(None);
    }
    match loc.get("substitutions").and_then(Value::as_object) {
        Some(subs) => substitution_entry(text, subs, source),
        None => Ok(Some(Entry::Text(text.to_string()))),
    }
}

/// Compiles the catalog `text` of the table `table` (the file's name without
/// its extension).
pub fn compile(table: &str, text: &str) -> Result<Compiled, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let root: Value = serde_json::from_str(text).map_err(|e| format!("not valid JSON: {e}"))?;
    let source = root
        .get("sourceLanguage")
        .and_then(Value::as_str)
        .filter(|s| valid_language(s))
        .ok_or("it has no valid sourceLanguage")?;
    let strings = root
        .get("strings")
        .and_then(Value::as_object)
        .ok_or("it has no strings")?;
    let mut problems: BTreeMap<(&str, String), Vec<&str>> = BTreeMap::new();
    let mut languages: BTreeMap<&str, BTreeMap<&str, Entry>> = BTreeMap::new();
    for (key, node) in strings {
        let translate = node.get("shouldTranslate").and_then(Value::as_bool) != Some(false);
        let localizations = node.get("localizations").and_then(Value::as_object);
        let mut source_done = false;
        for (language, loc) in localizations.into_iter().flatten() {
            let is_source = language == source;
            if !valid_language(language) {
                let why = format!("'{language}' is not a language code");
                problems.entry((key, why)).or_default().push(language);
                continue;
            }
            if !translate && !is_source {
                continue;
            }
            match entry(key, loc, is_source) {
                Ok(Some(found)) => {
                    languages.entry(language).or_default().insert(key, found);
                    source_done |= is_source;
                }
                Ok(None) => {}
                Err(why) => {
                    problems.entry((key, why)).or_default().push(language);
                    source_done |= is_source;
                }
            }
        }
        if !source_done {
            let own = Entry::Text(key.clone());
            languages.entry(source).or_default().insert(key, own);
        }
    }
    let notes = problems
        .into_iter()
        .map(|((key, why), languages)| {
            format!("'{key}' is not compiled ({}): {why}", languages.join(", "))
        })
        .collect();
    let mut files = Vec::new();
    for (language, entries) in languages {
        let (mut texts, mut tables) = (Dictionary::new(), Dictionary::new());
        for (key, found) in entries {
            match found {
                Entry::Text(text) => texts.insert(key.to_string(), Plist::String(text)),
                Entry::Table(dict) => tables.insert(key.to_string(), Plist::Dictionary(dict)),
            };
        }
        let folder = lproj(language);
        if !texts.is_empty() {
            let mut bytes = Vec::new();
            Plist::Dictionary(texts)
                .to_writer_binary(&mut bytes)
                .map_err(|e| format!("cannot write {language} strings: {e}"))?;
            files.push((format!("{folder}/{table}.strings"), bytes));
        }
        if !tables.is_empty() {
            let mut bytes = Vec::new();
            Plist::Dictionary(tables)
                .to_writer_xml(&mut bytes)
                .map_err(|e| format!("cannot write {language} stringsdict: {e}"))?;
            files.push((format!("{folder}/{table}.stringsdict"), bytes));
        }
    }
    Ok(Compiled { files, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CATALOG: &str = r#"{
      "sourceLanguage": "en",
      "version": "1.0",
      "strings": {
        "Hello": {"localizations": {
          "en": {"stringUnit": {"state": "translated", "value": "Hello!"}},
          "tr": {"stringUnit": {"state": "translated", "value": "Merhaba!"}},
          "de": {"stringUnit": {"state": "new", "value": ""}},
          "pt-BR": {"stringUnit": {"state": "needs_review", "value": "Ola!"}}
        }},
        "Only source key": {},
        "Brand": {"shouldTranslate": false, "localizations": {
          "en": {"stringUnit": {"state": "translated", "value": "Acme"}},
          "tr": {"stringUnit": {"state": "translated", "value": "Acme TR"}}
        }},
        "%lld items": {"localizations": {
          "en": {"variations": {"plural": {
            "one": {"stringUnit": {"state": "translated", "value": "%lld item"}},
            "other": {"stringUnit": {"state": "translated", "value": "%lld items"}}
          }}},
          "tr": {"variations": {"plural": {
            "other": {"stringUnit": {"state": "translated", "value": "%lld oge"}}
          }}}
        }},
        "Tap": {"localizations": {"en": {"variations": {"device": {
          "iphone": {"stringUnit": {"state": "translated", "value": "Tap"}},
          "other": {"stringUnit": {"state": "translated", "value": "Click"}}
        }}}}},
        "Files": {"localizations": {"en": {
          "stringUnit": {"state": "translated", "value": "%#@count@ in folder"},
          "substitutions": {"count": {"argNum": 1, "formatSpecifier": "lld", "variations": {"plural": {
            "one": {"stringUnit": {"state": "translated", "value": "%arg file"}},
            "other": {"stringUnit": {"state": "translated", "value": "%arg files"}}
          }}}}
        }}},
        "Bad": {"localizations": {"en": {"variations": {"plural": {
          "one": {"stringUnit": {"state": "translated", "value": "one"}}
        }}}}}
      }
    }"#;

    fn strings(compiled: &Compiled, path: &str) -> Dictionary {
        let (_, bytes) = compiled.files.iter().find(|(p, _)| p == path).unwrap();
        let value = Plist::from_reader(std::io::Cursor::new(bytes)).unwrap();
        value.into_dictionary().unwrap()
    }

    fn text<'a>(dict: &'a Dictionary, key: &str) -> Option<&'a str> {
        dict.get(key)?.as_string()
    }

    #[test]
    fn compiles_one_strings_file_per_language() {
        let compiled = compile("Localizable", CATALOG).unwrap();
        let mut paths: Vec<&str> = compiled.files.iter().map(|(p, _)| p.as_str()).collect();
        paths.sort();
        assert_eq!(
            paths,
            [
                "en.lproj/Localizable.strings",
                "en.lproj/Localizable.stringsdict",
                "pt-BR.lproj/Localizable.strings",
                "tr.lproj/Localizable.strings",
                "tr.lproj/Localizable.stringsdict",
            ]
        );
        let en = strings(&compiled, "en.lproj/Localizable.strings");
        assert_eq!(text(&en, "Hello"), Some("Hello!"));
        assert_eq!(text(&en, "Only source key"), Some("Only source key"));
        assert_eq!(text(&en, "Brand"), Some("Acme"));
        let tr = strings(&compiled, "tr.lproj/Localizable.strings");
        assert_eq!(text(&tr, "Hello"), Some("Merhaba!"));
        assert!(tr.get("Brand").is_none(), "shouldTranslate is false");
        assert!(tr.get("Only source key").is_none());
        let pt = strings(&compiled, "pt-BR.lproj/Localizable.strings");
        assert_eq!(text(&pt, "Hello"), Some("Ola!"), "needs_review ships");
        assert!(
            compiled.files.iter().all(|(p, _)| !p.starts_with("de.")),
            "state new does not ship"
        );
    }

    #[test]
    fn compiles_plural_device_and_substitution_entries_to_stringsdict() {
        let compiled = compile("Localizable", CATALOG).unwrap();
        let dict = strings(&compiled, "en.lproj/Localizable.stringsdict");
        let plural = dict.get("%lld items").unwrap().as_dictionary().unwrap();
        assert_eq!(text(plural, "NSStringLocalizedFormatKey"), Some("%#@arg1@"));
        let rule = plural.get("arg1").unwrap().as_dictionary().unwrap();
        assert_eq!(
            text(rule, "NSStringFormatSpecTypeKey"),
            Some("NSStringPluralRuleType")
        );
        assert_eq!(text(rule, "NSStringFormatValueTypeKey"), Some("lld"));
        assert_eq!(text(rule, "one"), Some("%lld item"));
        assert_eq!(text(rule, "other"), Some("%lld items"));
        let device = dict.get("Tap").unwrap().as_dictionary().unwrap();
        let rule = device.get("device").unwrap().as_dictionary().unwrap();
        assert_eq!(
            text(rule, "NSStringFormatSpecTypeKey"),
            Some("NSStringDeviceSpecificRuleType")
        );
        assert_eq!(text(rule, "iphone"), Some("Tap"));
        let files = dict.get("Files").unwrap().as_dictionary().unwrap();
        assert_eq!(
            text(files, "NSStringLocalizedFormatKey"),
            Some("%#@count@ in folder")
        );
        let count = files.get("count").unwrap().as_dictionary().unwrap();
        assert_eq!(text(count, "other"), Some("%arg files"));
        let tr = strings(&compiled, "tr.lproj/Localizable.stringsdict");
        assert!(tr.get("%lld items").is_some());
        assert!(!dict.contains_key("Bad"));
        assert!(
            compiled
                .notes
                .iter()
                .any(|n| n.contains("'Bad'") && n.contains("'other'")),
            "{:?}",
            compiled.notes
        );
    }

    #[test]
    fn names_the_table_after_the_file_and_rejects_bad_catalogs() {
        let compiled = compile("InfoPlist", CATALOG).unwrap();
        assert!(compiled
            .files
            .iter()
            .any(|(p, _)| p == "tr.lproj/InfoPlist.strings"));
        assert!(compile("T", "{").unwrap_err().contains("JSON"));
        assert!(compile("T", r#"{"strings": {}}"#).is_err());
        assert!(compile("T", r#"{"sourceLanguage": "../x", "strings": {}}"#).is_err());
        let empty = compile("T", r#"{"sourceLanguage": "en", "strings": {}}"#).unwrap();
        assert!(empty.files.is_empty());
        let odd = r#"{"sourceLanguage": "en", "strings": {"k": {"localizations": {
            "a/b": {"stringUnit": {"state": "translated", "value": "x"}}}}}}"#;
        let compiled = compile("T", odd).unwrap();
        assert!(compiled.notes[0].contains("a/b"));
        assert_eq!(lproj("zh-Hans"), "zh-Hans.lproj");
    }

    #[test]
    fn finds_the_first_format_specifier() {
        for (text, expected) in [
            ("%lld items", Some("lld")),
            ("100%% of %d", Some("d")),
            ("%1$@ and %2$lld", Some("@")),
            ("%.2f", Some("f")),
            ("%#@count@ then %ld", Some("ld")),
            ("none", None),
        ] {
            assert_eq!(value_type(text).as_deref(), expected, "{text}");
        }
    }
}
