//! The wire protocol of the Swift compiler's macro plugins: frames of JSON.
//! Only what the SwiftData macros need; unknown fields are ignored.

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

/// The newest protocol version we answer with.
const VERSION: u32 = 7;

/// Reads one frame (8 byte little-endian length, then JSON). `None` at EOF.
pub fn read_frame(input: &mut impl Read) -> std::io::Result<Option<Vec<u8>>> {
    let mut header = [0u8; 8];
    match input.read_exact(&mut header) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let len = usize::try_from(u64::from_le_bytes(header))
        .map_err(|_| std::io::Error::other("frame too large"))?;
    let mut body = vec![0u8; len];
    input.read_exact(&mut body)?;
    Ok(Some(body))
}

pub fn write_frame(output: &mut impl Write, body: &[u8]) -> std::io::Result<()> {
    output.write_all(&(body.len() as u64).to_le_bytes())?;
    output.write_all(body)?;
    output.flush()
}

#[derive(Debug, Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Location {
    pub file_name: String,
    pub offset: usize,
}

/// A piece of the user's source.
#[derive(Debug, Default, Clone, Deserialize)]
#[serde(default)]
pub struct Syntax {
    pub source: String,
    pub location: Location,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MacroRef {
    pub type_name: String,
    pub name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Attached {
    #[serde(rename = "macro")]
    pub macro_ref: MacroRef,
    pub macro_role: String,
    pub attribute_syntax: Syntax,
    pub decl_syntax: Syntax,
    pub extended_type_syntax: Option<Syntax>,
    pub conformance_list_syntax: Option<Syntax>,
    pub lexical_context: Vec<Syntax>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Freestanding {
    #[serde(rename = "macro")]
    pub macro_ref: MacroRef,
    pub macro_role: Option<String>,
    pub syntax: Syntax,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Position {
    pub file_name: String,
    pub offset: usize,
}

/// All six keys are always sent: the compiler requires them.
#[derive(Debug, Serialize)]
pub struct Diagnostic {
    pub message: String,
    pub severity: Severity,
    pub position: Position,
    pub highlights: [(); 0],
    pub notes: [(); 0],
    #[serde(rename = "fixIts")]
    pub fix_its: [(); 0],
}

impl Diagnostic {
    pub fn new(severity: Severity, message: String, file_name: &str, offset: usize) -> Self {
        Diagnostic {
            message,
            severity,
            position: Position {
                file_name: file_name.to_string(),
                offset,
            },
            highlights: [],
            notes: [],
            fix_its: [],
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Expansion {
    /// Omitted when the expansion failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expanded_source: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Expansion {
    pub fn ok(source: String) -> Self {
        Expansion {
            expanded_source: Some(source),
            diagnostics: Vec::new(),
        }
    }

    pub fn failed(diagnostics: Vec<Diagnostic>) -> Self {
        Expansion {
            expanded_source: None,
            diagnostics,
        }
    }
}

/// Answers one message. `Err` is a message we do not understand.
pub fn handle(body: &[u8]) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_slice(body).map_err(|e| format!("not JSON: {e}"))?;
    let (kind, fields) = value
        .as_object()
        .and_then(|o| o.iter().next())
        .ok_or_else(|| "not a message object".to_string())?;
    let bad = |e: serde_json::Error| format!("bad {kind}: {e}");
    let reply = match kind.as_str() {
        "getCapability" => {
            let asked = fields
                .pointer("/capability/protocolVersion")
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let version = u32::try_from(asked).unwrap_or(VERSION).min(VERSION);
            serde_json::json!({"getCapabilityResult": {"capability": {
                "protocolVersion": version, "features": []}}})
        }
        "expandAttachedMacro" => {
            let request = Attached::deserialize(fields).map_err(bad)?;
            let result = crate::expand::attached(&request);
            serde_json::json!({ "expandMacroResult": result })
        }
        "expandFreestandingMacro" => {
            let request = Freestanding::deserialize(fields).map_err(bad)?;
            let result = crate::expand::freestanding(&request);
            serde_json::json!({ "expandMacroResult": result })
        }
        other => return Err(format!("unknown message '{other}'")),
    };
    serde_json::to_string(&reply).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let mut bytes = Vec::new();
        write_frame(&mut bytes, b"{\"a\":1}").unwrap();
        assert_eq!(&bytes[..8], &7u64.to_le_bytes());
        let mut input = &bytes[..];
        assert_eq!(read_frame(&mut input).unwrap().unwrap(), b"{\"a\":1}");
        assert!(read_frame(&mut input).unwrap().is_none());
    }

    #[test]
    fn answers_the_capability_request() {
        let reply = handle(br#"{"getCapability":{"capability":{"protocolVersion":8}}}"#).unwrap();
        assert_eq!(
            reply,
            r#"{"getCapabilityResult":{"capability":{"features":[],"protocolVersion":7}}}"#
        );
        let older = handle(br#"{"getCapability":{"capability":{"protocolVersion":5}}}"#).unwrap();
        assert!(older.contains("\"protocolVersion\":5"));
    }

    #[test]
    fn rejects_unknown_messages() {
        assert!(handle(br#"{"loadPluginLibrary":{}}"#)
            .unwrap_err()
            .contains("unknown"));
        assert!(handle(b"nope").is_err());
        assert!(handle(b"[]").is_err());
    }
}
