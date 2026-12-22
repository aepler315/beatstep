//! Diagnostics shared by all modules (spec 03 sec 7). Warnings never stop the pipeline.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level3 {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diag {
    pub level: Level3,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
}

impl Diag {
    pub fn new(level: Level3, code: &str, message: impl Into<String>) -> Self {
        Diag {
            level,
            code: code.to_string(),
            message: message.into(),
            path: String::new(),
        }
    }
    pub fn error(code: &str, message: impl Into<String>) -> Self {
        Self::new(Level3::Error, code, message)
    }
    pub fn warning(code: &str, message: impl Into<String>) -> Self {
        Self::new(Level3::Warning, code, message)
    }
    pub fn info(code: &str, message: impl Into<String>) -> Self {
        Self::new(Level3::Info, code, message)
    }
    pub fn at(mut self, path: impl Into<String>) -> Self {
        self.path = path.into();
        self
    }
}

pub type Diagnostics = Vec<Diag>;

/// A value plus the diagnostics produced while making it. `value` is `None` only if an `error` diag exists.
#[derive(Debug, Clone)]
pub struct Outcome<T> {
    pub value: Option<T>,
    pub diags: Diagnostics,
}

impl<T> Outcome<T> {
    pub fn ok(value: T, diags: Diagnostics) -> Self {
        Outcome {
            value: Some(value),
            diags,
        }
    }
    pub fn fail(diags: Diagnostics) -> Self {
        debug_assert!(diags.iter().any(|d| d.level == Level3::Error));
        Outcome { value: None, diags }
    }
    pub fn has_error(&self) -> bool {
        self.diags.iter().any(|d| d.level == Level3::Error)
    }
}
