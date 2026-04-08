use std::collections::BTreeMap;
use std::fmt;

use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    /// Bitmask value for use in LevelFilter.
    pub fn as_bit(self) -> u8 {
        match self {
            Level::Trace => 1,
            Level::Debug => 2,
            Level::Info => 4,
            Level::Warn => 8,
            Level::Error => 16,
        }
    }

    /// Array index for per-level count tracking (0=Trace .. 4=Error).
    pub fn index(self) -> usize {
        match self {
            Level::Trace => 0,
            Level::Debug => 1,
            Level::Info => 2,
            Level::Warn => 3,
            Level::Error => 4,
        }
    }
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Level::Trace => write!(f, "TRACE"),
            Level::Debug => write!(f, "DEBUG"),
            Level::Info => write!(f, "INFO"),
            Level::Warn => write!(f, "WARN"),
            Level::Error => write!(f, "ERROR"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    String(String),
    Integer(i64),
    Float(f64),
    Bool(bool),
}

impl Eq for Value {}

#[allow(clippy::derived_hash_with_manual_eq)]
impl std::hash::Hash for Value {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Value::String(s) => s.hash(state),
            Value::Integer(n) => n.hash(state),
            Value::Float(f) => f.to_bits().hash(state),
            Value::Bool(b) => b.hash(state),
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::String(s) => write!(f, "{s}"),
            Value::Integer(n) => write!(f, "{n}"),
            Value::Float(n) => write!(f, "{n}"),
            Value::Bool(b) => write!(f, "{b}"),
        }
    }
}

impl Value {
    /// Parse a string into the most specific Value type possible.
    pub fn from_str_infer(s: &str) -> Value {
        if let Ok(n) = s.parse::<i64>() {
            return Value::Integer(n);
        }
        if let Ok(n) = s.parse::<f64>() {
            return Value::Float(n);
        }
        match s {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(s.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SourceLocation {
    pub file: String,
    pub line: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpanContext {
    pub name: String,
    pub fields: BTreeMap<String, Value>,
}

/// A single parsed log entry, normalized from any tracing_subscriber format.
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub timestamp: Option<DateTime<Utc>>,
    pub level: Level,
    pub target: String,
    pub message: String,
    pub fields: BTreeMap<String, Value>,
    /// Span context chain, ordered from root (outermost) to leaf (innermost).
    pub spans: Vec<SpanContext>,
    pub source_location: Option<SourceLocation>,
    /// The original unparsed text that produced this entry.
    pub raw: String,
}

impl LogEntry {
    /// Resolve a field by name, checking pseudo-fields first, then entry fields,
    /// then span fields. Pseudo-fields: "level", "target", "message".
    pub fn resolve_field(&self, name: &str) -> Option<Value> {
        match name {
            "level" => Some(Value::String(self.level.to_string())),
            "target" => Some(Value::String(self.target.clone())),
            "message" => Some(Value::String(self.message.clone())),
            _ => {
                if let Some(v) = self.fields.get(name) {
                    return Some(v.clone());
                }
                for span in &self.spans {
                    if let Some(v) = span.fields.get(name) {
                        return Some(v.clone());
                    }
                }
                None
            }
        }
    }
}
