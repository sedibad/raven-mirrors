//! Machine readable and human readable reports of a finished run.
#![allow(unused_imports)]

mod csv;
mod markdown;
mod model;
mod table;
mod text;
mod time;
mod units;

pub use model::{Counts, Report, Row, SCHEMA_VERSION};
pub use time::rfc3339;
pub use units::{human_age, human_duration, human_speed};

/// Output formats a report can be rendered in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
    Csv,
    Markdown,
}

impl Format {
    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "text" | "table" => Some(Self::Text),
            "json" => Some(Self::Json),
            "csv" => Some(Self::Csv),
            "markdown" | "md" => Some(Self::Markdown),
            _ => None,
        }
    }
}

impl Report {
    pub fn render(&self, format: Format) -> Result<String, serde_json::Error> {
        Ok(match format {
            Format::Text => self.to_text(),
            Format::Json => self.to_json()?,
            Format::Csv => self.to_csv(),
            Format::Markdown => self.to_markdown(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_names() {
        assert_eq!(Format::parse("MD"), Some(Format::Markdown));
        assert_eq!(Format::parse(" table "), Some(Format::Text));
        assert_eq!(Format::parse("json"), Some(Format::Json));
        assert_eq!(Format::parse("csv"), Some(Format::Csv));
        assert_eq!(Format::parse("xml"), None);
    }

    #[test]
    fn every_format_renders() {
        let r = model::sample_report();
        for f in [Format::Text, Format::Json, Format::Csv, Format::Markdown] {
            assert!(r.render(f).unwrap().contains("mirror-a.example"), "{f:?}");
        }
    }
}
