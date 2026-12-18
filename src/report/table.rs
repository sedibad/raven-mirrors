//! One table model shared by the text, CSV and Markdown renderers.
use super::model::{Report, Row};
use super::units::{human_age, human_speed};
use crate::console::sanitize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    pub headers: Vec<(&'static str, Align)>,
    pub rows: Vec<Vec<String>>,
}

fn dash() -> String {
    "-".into()
}

fn verdict(row: &Row) -> String {
    match row.verified {
        Some(true) => "yes".into(),
        Some(false) => "no".into(),
        None => dash(),
    }
}

impl Table {
    /// Builds the display table: human units, remote text stripped of control characters.
    pub fn human(report: &Report) -> Self {
        let any_reason = report.mirrors.iter().any(|r| !r.reasons.is_empty());
        let mut headers = vec![
            ("#", Align::Right),
            ("Country", Align::Left),
            ("Speed", Align::Right),
            ("Connect", Align::Right),
            ("Score", Align::Right),
            ("Verified", Align::Left),
            ("DB age", Align::Right),
            ("URL", Align::Left),
        ];
        if any_reason {
            headers.push(("Rejected because", Align::Left));
        }
        let rows = report
            .mirrors
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let mut cells = vec![
                    (i + 1).to_string(),
                    r.country.as_deref().map_or_else(dash, sanitize),
                    r.speed_bps.map_or_else(dash, human_speed),
                    r.connect_ms.map_or_else(dash, |m| format!("{m:.0} ms")),
                    r.score.map_or_else(dash, |s| format!("{s:.3}")),
                    verdict(r),
                    r.db_age_secs.map_or_else(dash, human_age),
                    sanitize(&r.url),
                ];
                if any_reason {
                    cells.push(sanitize(&r.reasons.join("; ")));
                }
                cells
            })
            .collect();
        Self { headers, rows }
    }

    /// Builds the data table: raw numbers in fixed units, for spreadsheets and scripts.
    pub fn raw(report: &Report) -> Self {
        let num =
            |v: Option<f64>, digits: usize| v.map_or_else(String::new, |x| format!("{x:.digits$}"));
        let headers = vec![
            ("rank", Align::Right),
            ("url", Align::Left),
            ("country", Align::Left),
            ("speed_bps", Align::Right),
            ("connect_ms", Align::Right),
            ("score", Align::Right),
            ("verified", Align::Left),
            ("db_age_secs", Align::Right),
            ("reasons", Align::Left),
        ];
        let rows = report
            .mirrors
            .iter()
            .enumerate()
            .map(|(i, r)| {
                vec![
                    (i + 1).to_string(),
                    sanitize(&r.url),
                    r.country.as_deref().map(sanitize).unwrap_or_default(),
                    num(r.speed_bps, 0),
                    num(r.connect_ms, 1),
                    num(r.score, 4),
                    r.verified.map_or_else(String::new, |v| v.to_string()),
                    r.db_age_secs.map_or_else(String::new, |a| a.to_string()),
                    sanitize(&r.reasons.join("; ")),
                ]
            })
            .collect();
        Self { headers, rows }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::model::sample_report;

    #[test]
    fn human_table_uses_units() {
        let t = Table::human(&sample_report());
        assert_eq!(t.headers.len(), 9);
        assert_eq!(t.rows[0][2], "25.4 MB/s");
        assert_eq!(t.rows[0][3], "18 ms");
        assert_eq!(t.rows[0][6], "3h 00m");
        assert_eq!(t.rows[1][5], "no");
        assert_eq!(t.rows[1][8], "database 5d behind");
    }

    #[test]
    fn reason_column_only_when_needed() {
        let mut r = sample_report();
        r.mirrors.truncate(1);
        assert_eq!(Table::human(&r).headers.len(), 8);
    }

    #[test]
    fn raw_table_keeps_numbers_plain() {
        let t = Table::raw(&sample_report());
        assert_eq!(t.rows[0][3], "25400000");
        assert_eq!(t.rows[0][5], "0.9120");
        assert_eq!(t.rows[0][6], "true");
        assert_eq!(t.rows[0][8], "");
    }

    #[test]
    fn control_characters_never_reach_cells() {
        let mut r = sample_report();
        r.mirrors[0].url = "https://x/\u{1b}[31m\nnext".into();
        let t = Table::human(&r);
        assert!(!t.rows[0][7].contains('\u{1b}') && !t.rows[0][7].contains('\n'));
    }
}
