//! Errors of loading and checking a configuration file.
use std::fmt;
use std::path::PathBuf;

/// One problem found in the file, with its position when it could be located.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Dotted key such as `target.arch.eps`.
    pub key: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
    pub message: String,
}

impl Issue {
    pub fn new(key: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            line: None,
            column: None,
            message: message.into(),
        }
    }
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let (Some(line), Some(column)) = (self.line, self.column) {
            write!(f, "line {line}, column {column}: ")?;
        }
        write!(f, "{}: {}", self.key, self.message)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config file {}: {source}", path.display())]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("config file {} does not exist", .0.display())]
    Missing(PathBuf),
    #[error("config file {} is not a regular file", .0.display())]
    NotAFile(PathBuf),
    #[error("config file {} is {size} bytes, the limit is {limit}", path.display())]
    TooLarge {
        path: PathBuf,
        size: u64,
        limit: u64,
    },
    #[error("refusing config file {}: {reason}", path.display())]
    Unsafe { path: PathBuf, reason: String },
    #[error("{}:{line}:{column}: {message}", path.display())]
    Syntax {
        path: PathBuf,
        line: usize,
        column: usize,
        message: String,
    },
    #[error("{}: invalid configuration{}", path.display(), list(issues))]
    Invalid { path: PathBuf, issues: Vec<Issue> },
}

fn list(issues: &[Issue]) -> String {
    issues.iter().map(|i| format!("\n  {i}")).collect()
}

pub type Result<T> = std::result::Result<T, ConfigError>;

impl From<ConfigError> for crate::error::Error {
    fn from(e: ConfigError) -> Self {
        Self::Source(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_display_includes_position_when_known() {
        let mut i = Issue::new("defaults.eps", "must be finite");
        assert_eq!(i.to_string(), "defaults.eps: must be finite");
        i.line = Some(4);
        i.column = Some(1);
        assert_eq!(
            i.to_string(),
            "line 4, column 1: defaults.eps: must be finite"
        );
    }

    #[test]
    fn invalid_lists_every_issue() {
        let e = ConfigError::Invalid {
            path: "c.toml".into(),
            issues: vec![Issue::new("a", "x"), Issue::new("b", "y")],
        };
        assert_eq!(
            e.to_string(),
            "c.toml: invalid configuration\n  a: x\n  b: y"
        );
    }

    #[test]
    fn converts_into_the_app_error() {
        let e: crate::error::Error = ConfigError::Missing("/x".into()).into();
        assert!(e.to_string().contains("/x"));
    }
}
