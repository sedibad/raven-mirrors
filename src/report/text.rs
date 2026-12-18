//! Aligned plain text report.
use super::model::Report;
use super::table::{Align, Table};
use super::time::rfc3339;
use super::units::human_duration;
use std::fmt::Write;

/// Pads to a width counted in characters.
fn pad(cell: &str, width: usize, align: Align) -> String {
    let fill = width.saturating_sub(cell.chars().count());
    match align {
        Align::Left => format!("{cell}{}", " ".repeat(fill)),
        Align::Right => format!("{}{cell}", " ".repeat(fill)),
    }
}

impl Table {
    pub fn to_text(&self) -> String {
        let widths: Vec<usize> = self
            .headers
            .iter()
            .enumerate()
            .map(|(i, (title, _))| {
                self.rows
                    .iter()
                    .filter_map(|r| r.get(i))
                    .map(|c| c.chars().count())
                    .chain([title.chars().count()])
                    .max()
                    .unwrap_or(0)
            })
            .collect();
        let line = |cells: Vec<(&str, Align)>| {
            let parts: Vec<String> = cells
                .iter()
                .zip(&widths)
                .map(|((c, a), w)| pad(c, *w, *a))
                .collect();
            format!("{}\n", parts.join("  ").trim_end())
        };
        let mut out = line(
            self.headers
                .iter()
                .map(|(t, _)| (*t, Align::Left))
                .collect(),
        );
        let rule: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
        out.push_str(&format!("{}\n", rule.join("  ")));
        for row in &self.rows {
            out.push_str(&line(
                row.iter()
                    .zip(&self.headers)
                    .map(|(c, (_, a))| (c.as_str(), *a))
                    .collect(),
            ));
        }
        out
    }
}

impl Report {
    pub fn to_text(&self) -> String {
        let c = &self.counts;
        let mut out = String::new();
        // Writing to a String cannot fail.
        let _ = writeln!(
            out,
            "Target {}, started {}, took {}",
            crate::console::sanitize(&self.target),
            rfc3339(self.started_unix),
            human_duration(self.duration_ms)
        );
        let _ = writeln!(
            out,
            "Loaded {} -> filtered {} -> tested {} -> verified {} -> output {}\n",
            c.loaded, c.filtered, c.tested, c.verified, c.output
        );
        out.push_str(&Table::human(self).to_text());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::model::{Row, sample_report};

    #[test]
    fn columns_line_up() {
        let text = sample_report().to_text();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines[0],
            "Target arch, started 2023-11-14T22:13:20Z, took 12.3 s"
        );
        assert!(lines[1].starts_with("Loaded 500 -> filtered 300"));
        let header = lines[3];
        let first = lines[5];
        assert!(header.starts_with("#  Country"));
        // The URL column starts at the same offset in header and rows.
        let at = header.find("URL").unwrap();
        assert_eq!(first.find("https://").unwrap(), at);
        assert_eq!(lines[6].find("https://").unwrap(), at);
        assert!(lines[4].chars().all(|c| c == '-' || c == ' '));
    }

    #[test]
    fn right_aligned_numbers_share_their_right_edge() {
        let text = sample_report().to_text();
        let lines: Vec<&str> = text.lines().collect();
        let end = |l: &str, s: &str| l.find(s).unwrap() + s.len();
        assert_eq!(end(lines[5], "25.4 MB/s"), end(lines[6], "800 kB/s"));
    }

    #[test]
    fn wide_characters_count_as_one_column_each() {
        let mut r = sample_report();
        r.mirrors
            .push(Row::new("https://münchen.example/").country("DE"));
        let text = r.to_text();
        let at = text.lines().nth(3).unwrap().find("URL").unwrap();
        let last = text.lines().last().unwrap();
        assert_eq!(last.chars().position(|c| c == 'h').unwrap(), at);
    }

    #[test]
    fn empty_report_still_has_a_header() {
        let r = sample_report().with_rows(Vec::new());
        assert!(r.to_text().contains("URL"));
    }
}
