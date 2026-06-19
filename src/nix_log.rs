//! Parser for Nix's `--log-format internal-json` stream.
//!
//! Nix emits, on stderr, one line per event prefixed with the literal `@nix `
//! followed by a JSON object. This is the exact same machine-readable protocol
//! that `nix-output-monitor` consumes. We model only the subset we need.

use serde::Deserialize;
use serde_json::Value;

/// Activity types (the `type` field of `start`). Mirrors Nix's `ActivityType`.
/// The full set is listed for documentation even where we don't match on it.
#[allow(dead_code)]
pub mod act {
    pub const COPY_PATH: u64 = 100;
    pub const FILE_TRANSFER: u64 = 101;
    pub const REALISE: u64 = 102;
    pub const COPY_PATHS: u64 = 103;
    pub const BUILDS: u64 = 104;
    pub const BUILD: u64 = 105;
    pub const SUBSTITUTE: u64 = 108;
}

/// Result types (the `type` field of `result`). Mirrors Nix's `ResultType`.
#[allow(dead_code)]
pub mod res {
    pub const BUILD_LOG_LINE: u64 = 101;
    pub const SET_PHASE: u64 = 104;
    pub const PROGRESS: u64 = 105;
    pub const SET_EXPECTED: u64 = 106;
    pub const POST_BUILD_LOG_LINE: u64 = 107;
}

/// Verbosity levels (the `level` field). `error` is the lowest number.
pub mod lvl {
    pub const ERROR: i64 = 0;
    pub const WARN: i64 = 1;
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "action")]
// Some fields (level/parent) are parsed for completeness but not yet acted on.
#[allow(dead_code)]
pub enum NixEvent {
    #[serde(rename = "start")]
    Start {
        id: u64,
        #[serde(default)]
        level: i64,
        #[serde(default)]
        parent: u64,
        #[serde(default)]
        text: String,
        #[serde(rename = "type", default)]
        typ: u64,
        #[serde(default)]
        fields: Vec<Value>,
    },
    #[serde(rename = "stop")]
    Stop { id: u64 },
    #[serde(rename = "result")]
    Result {
        id: u64,
        #[serde(rename = "type", default)]
        typ: u64,
        #[serde(default)]
        fields: Vec<Value>,
    },
    #[serde(rename = "msg")]
    Msg {
        #[serde(default)]
        level: i64,
        #[serde(default)]
        msg: String,
    },
}

/// Parse a single line of Nix stderr into an event, if it is one.
///
/// Lines that don't carry the `@nix ` sentinel (e.g. plain human-readable
/// fallbacks) return `None`.
pub fn parse_line(line: &str) -> Option<NixEvent> {
    let json = line.strip_prefix("@nix ")?;
    serde_json::from_str(json).ok()
}

/// Helpers for pulling typed values out of the loosely-typed `fields` array.
pub trait FieldsExt {
    fn str_at(&self, i: usize) -> Option<&str>;
    fn u64_at(&self, i: usize) -> Option<u64>;
}

impl FieldsExt for Vec<Value> {
    fn str_at(&self, i: usize) -> Option<&str> {
        self.get(i).and_then(Value::as_str)
    }
    fn u64_at(&self, i: usize) -> Option<u64> {
        self.get(i).and_then(Value::as_u64)
    }
}

/// Turn `/nix/store/<hash>-hello-2.12.drv` into `hello-2.12`.
pub fn drv_to_name(drv_path: &str) -> String {
    let base = drv_path.rsplit('/').next().unwrap_or(drv_path);
    let base = base.strip_suffix(".drv").unwrap_or(base);
    // Strip the leading 32-char store hash + '-'.
    match base.split_once('-') {
        Some((hash, rest)) if hash.len() == 32 => rest.to_string(),
        _ => base.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_build_start() {
        let line = r#"@nix {"action":"start","id":42,"level":3,"parent":0,"text":"building '/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-hello-2.12.drv'","type":105,"fields":["/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-hello-2.12.drv","",1,1]}"#;
        match parse_line(line).unwrap() {
            NixEvent::Start { id, typ, fields, .. } => {
                assert_eq!(id, 42);
                assert_eq!(typ, act::BUILD);
                assert_eq!(drv_to_name(fields.str_at(0).unwrap()), "hello-2.12");
            }
            _ => panic!("expected start"),
        }
    }

    #[test]
    fn parses_log_line() {
        let line = r#"@nix {"action":"result","fields":["compiling foo.c"],"id":42,"type":101}"#;
        match parse_line(line).unwrap() {
            NixEvent::Result { id, typ, fields } => {
                assert_eq!(id, 42);
                assert_eq!(typ, res::BUILD_LOG_LINE);
                assert_eq!(fields.str_at(0).unwrap(), "compiling foo.c");
            }
            _ => panic!("expected result"),
        }
    }

    #[test]
    fn ignores_non_nix_lines() {
        assert!(parse_line("just some text").is_none());
    }
}
