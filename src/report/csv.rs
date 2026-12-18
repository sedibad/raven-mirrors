//! CSV output, safe to open in a spreadsheet.
use super::model::Report;
use super::table::Table;

/// Prefixes cells that a spreadsheet would run as a formula.
fn defuse(cell: &str) -> String {
    if cell.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        format!("'{cell}")
    } else {
        cell.to_string()
    }
}

/// RFC 4180 quoting, after formula protection.
pub fn escape_cell(cell: &str) -> String {
    let cell = defuse(cell);
    if cell.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", cell.replace('"', "\"\""))
    } else {
        cell
    }
}

impl Table {
    pub fn to_csv(&self) -> String {
        let join = |cells: Vec<String>| cells.join(",") + "\r\n";
        let mut out = join(self.headers.iter().map(|(t, _)| escape_cell(t)).collect());
        for row in &self.rows {
            out.push_str(&join(row.iter().map(|c| escape_cell(c)).collect()));
        }
        out
    }
}

impl Report {
    pub fn to_csv(&self) -> String {
        Table::raw(self).to_csv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::report::model::{Row, sample_report};

    #[test]
    fn plain_cells_stay_plain() {
        assert_eq!(escape_cell("abc 12.5"), "abc 12.5");
        assert_eq!(escape_cell(""), "");
    }

    #[test]
    fn quoting_follows_rfc_4180() {
        assert_eq!(escape_cell("a,b"), "\"a,b\"");
        assert_eq!(escape_cell("say \"hi\""), "\"say \"\"hi\"\"\"");
        assert_eq!(escape_cell("two\nlines"), "\"two\nlines\"");
        assert_eq!(escape_cell("cr\rhere"), "\"cr\rhere\"");
    }

    #[test]
    fn formulas_are_neutralised() {
        for (input, want) in [
            ("=1+1", "'=1+1"),
            ("+cmd", "'+cmd"),
            ("-2+3", "'-2+3"),
            ("@SUM(A1)", "'@SUM(A1)"),
            ("\t=x", "'\t=x"),
        ] {
            assert_eq!(escape_cell(input), want);
        }
        // The prefix is added first, then quoting applies to the whole cell.
        assert_eq!(
            escape_cell("=HYPERLINK(\"u\",\"x\")"),
            "\"'=HYPERLINK(\"\"u\"\",\"\"x\"\")\""
        );
        assert_eq!(escape_cell("a=b"), "a=b");
    }

    #[test]
    fn report_csv_has_header_and_one_line_per_row() {
        let csv = sample_report().to_csv();
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert_eq!(
            lines[0],
            "rank,url,country,speed_bps,connect_ms,score,verified,db_age_secs,reasons"
        );
        assert_eq!(
            lines[1],
            "1,https://mirror-a.example/arch/,DE,25400000,18.0,0.9120,true,10800,"
        );
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[3], "");
    }

    #[test]
    fn hostile_reason_cannot_break_out_of_its_cell() {
        let r = sample_report().with_rows(vec![
            Row::new("https://x.example/")
                .reject("=cmd|' /C calc'!A0")
                .reject("a,\"b\""),
        ]);
        let csv = r.to_csv();
        assert!(csv.contains("\"'=cmd|' /C calc'!A0; a,\"\"b\"\"\""));
        assert_eq!(csv.lines().count(), 2);
    }
}
