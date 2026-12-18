//! GitHub flavoured Markdown output.
use super::model::Report;
use super::table::{Align, Table};
use super::time::rfc3339;
use super::units::human_duration;

/// Escapes characters that Markdown would treat as syntax inside a table cell.
pub fn escape_cell(cell: &str) -> String {
    let mut out = String::with_capacity(cell.len());
    for c in cell.chars() {
        match c {
            '\\' | '|' | '`' | '<' | '>' | '*' | '[' | ']' => {
                out.push('\\');
                out.push(c);
            }
            '\n' | '\r' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}

impl Table {
    pub fn to_markdown(&self) -> String {
        let row = |cells: Vec<String>| format!("| {} |\n", cells.join(" | "));
        let mut out = row(self.headers.iter().map(|(t, _)| escape_cell(t)).collect());
        out.push_str(&row(self
            .headers
            .iter()
            .map(|(_, a)| match a {
                Align::Left => ":---".into(),
                Align::Right => "---:".into(),
            })
            .collect()));
        for r in &self.rows {
            out.push_str(&row(r.iter().map(|c| escape_cell(c)).collect()));
        }
        out
    }
}

impl Report {
    pub fn to_markdown(&self) -> String {
        let c = &self.counts;
        format!(
            "## Mirrors for {}\n\nStarted {}, took {}. Loaded {}, filtered {}, tested {}, verified {}, output {}.\n\n{}",
            escape_cell(&self.target),
            rfc3339(self.started_unix),
            human_duration(self.duration_ms),
            c.loaded,
            c.filtered,
            c.tested,
            c.verified,
            c.output,
            Table::human(self).to_markdown()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::model::{Row, sample_report};

    #[test]
    fn escapes_markup() {
        assert_eq!(escape_cell("a|b"), "a\\|b");
        assert_eq!(
            escape_cell("`x` <b>*y*</b>"),
            "\\`x\\` \\<b\\>\\*y\\*\\</b\\>"
        );
        assert_eq!(escape_cell("[l](u)"), "\\[l\\](u)");
        assert_eq!(escape_cell("back\\slash"), "back\\\\slash");
        assert_eq!(escape_cell("one\ntwo"), "one two");
        assert_eq!(escape_cell("plain"), "plain");
    }

    #[test]
    fn table_has_header_rule_and_rows() {
        let md = sample_report().to_markdown();
        let lines: Vec<&str> = md.lines().collect();
        assert_eq!(lines[0], "## Mirrors for arch");
        let table: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| l.starts_with('|'))
            .collect();
        assert_eq!(table.len(), 4);
        assert!(table[0].starts_with("| \\# |") || table[0].starts_with("| # |"));
        assert_eq!(
            table[1],
            "| ---: | :--- | ---: | ---: | ---: | :--- | ---: | :--- | :--- |"
        );
        assert!(
            table[2].contains("25.4 MB/s") && table[2].contains("https://mirror-a.example/arch/")
        );
        assert!(table.iter().all(|l| l.matches(" | ").count() == 8));
    }

    #[test]
    fn hostile_cells_cannot_add_columns_or_rows() {
        let r = sample_report().with_rows(vec![
            Row::new("https://x.example/|evil").reject("a | b\n| c |"),
        ]);
        let md = r.to_markdown();
        let table: Vec<&str> = md.lines().filter(|l| l.starts_with('|')).collect();
        assert_eq!(table.len(), 3);
        assert_eq!(table[2].matches(" | ").count(), 8);
    }
}
