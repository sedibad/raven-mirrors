//! TOML configuration file: locations, strict schema, validation and command line overrides.
#![allow(unused_imports)]

pub mod countries;
mod error;
mod model;
mod overrides;
pub mod schema;
mod source;
mod span;
mod validate;

pub use error::{ConfigError, Issue, Result};
pub use model::{
    Config, HistorySettings, OutputFormat, OutputSettings, Protocol, ScoreSettings, Tuning,
};
pub use overrides::{Override, Value, env_name, to_args};
pub use schema::example;
pub use source::{MAX_BYTES, load_located};

static HISTORY: std::sync::OnceLock<crate::history::Params> = std::sync::OnceLock::new();

/// Remembers the `[history]` settings of the loaded file for this run.
pub fn set_history(params: crate::history::Params) {
    let _ = HISTORY.set(params);
}

/// The history settings of this run: the file's, or the built-in ones.
pub fn history_params() -> crate::history::Params {
    HISTORY.get().cloned().unwrap_or_default()
}
