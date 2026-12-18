//! Terminal styling. Pure functions, so every rule is testable without a terminal.

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

/// Colour rules: `--color` first, then `NO_COLOR`, `CLICOLOR_FORCE`, `TERM=dumb`, then the tty.
pub fn colors_enabled(
    mode: ColorMode,
    is_tty: bool,
    no_color: bool,
    force: bool,
    dumb: bool,
) -> bool {
    match mode {
        ColorMode::Always => true,
        ColorMode::Never => false,
        ColorMode::Auto => !no_color && !dumb && (is_tty || force),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub on: bool,
}

impl Palette {
    fn paint(self, code: &str, text: &str) -> String {
        if self.on {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }
    pub fn bold(self, t: &str) -> String {
        self.paint("1", t)
    }
    pub fn dim(self, t: &str) -> String {
        self.paint("2", t)
    }
    pub fn red(self, t: &str) -> String {
        self.paint("31", t)
    }
    pub fn green(self, t: &str) -> String {
        self.paint("32", t)
    }
    pub fn yellow(self, t: &str) -> String {
        self.paint("33", t)
    }
    pub fn cyan(self, t: &str) -> String {
        self.paint("1;36", t)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Stage,
    Good,
    Bad,
    Info,
}

/// Decides how a log line looks. The program's messages start with an upper case tag.
pub fn classify(message: &str) -> Kind {
    let lower = message.to_ascii_lowercase();
    if [
        "failed",
        "rejected",
        "retry",
        "not saved",
        "no trusted",
        "skipped",
    ]
    .iter()
    .any(|w| lower.contains(w))
    {
        return Kind::Bad;
    }
    if message.starts_with("VERIFIED") || message.starts_with("REFERENCE") {
        return Kind::Good;
    }
    let head: String = message
        .chars()
        .take_while(|c| *c != ':' && *c != ',')
        .collect();
    let shouting = head.chars().any(|c| c.is_ascii_uppercase())
        && head
            .chars()
            .all(|c| !c.is_ascii_lowercase() && c != '/' && c != '.');
    if shouting && head.chars().count() <= 40 {
        Kind::Stage
    } else {
        Kind::Info
    }
}

pub fn human_speed(bytes_per_second: f64) -> String {
    if bytes_per_second >= 1e6 {
        format!("{:.1} MB/s", bytes_per_second / 1e6)
    } else {
        format!("{:.0} kB/s", bytes_per_second / 1e3)
    }
}

/// A bar of `width` cells, filled by `fraction` (clamped to 0..=1, NaN counts as 0).
pub fn bar(fraction: f64, width: usize) -> String {
    let f = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = (f * width as f64).round() as usize;
    format!(
        "{}{}",
        "█".repeat(filled),
        "░".repeat(width - filled.min(width))
    )
}

pub struct ResultRow {
    pub speed: f64,
    pub connect_ms: u128,
    pub country: Option<String>,
    pub score: Option<f64>,
    pub url: String,
}

/// The final table. The URL is the last column and is never cut, so it can be copied.
pub fn results_table(rows: &[ResultRow], p: Palette) -> Vec<String> {
    let best = rows.iter().map(|r| r.speed).fold(0.0_f64, f64::max);
    let width = rows.len().to_string().len().max(2);
    let mut out = vec![p.dim(&format!(
        "{:>width$}  {:<12} {:<10}  {:>9}  {:>2}  {:>5}  {}",
        "#", "speed", "", "1st byte", "cc", "score", "mirror"
    ))];
    for (i, r) in rows.iter().enumerate() {
        let fraction = if best > 0.0 { r.speed / best } else { 0.0 };
        let speed = format!("{:<12}", human_speed(r.speed));
        let speed = if i == 0 { p.green(&speed) } else { speed };
        let score = r
            .score
            .map_or_else(|| "-".to_string(), |s| format!("{:.2}", s));
        out.push(format!(
            "{:>width$}  {} {}  {:>7}ms  {:>2}  {:>5}  {}",
            i + 1,
            speed,
            p.cyan(&bar(fraction, 10)),
            r.connect_ms,
            r.country.as_deref().unwrap_or("--"),
            score,
            p.bold(&r.url)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Palette = Palette { on: true };
    const OFF: Palette = Palette { on: false };

    #[test]
    fn colour_rules() {
        use ColorMode::*;
        assert!(
            !colors_enabled(Auto, true, true, false, false),
            "NO_COLOR wins"
        );
        assert!(
            !colors_enabled(Auto, true, false, false, true),
            "dumb terminal"
        );
        assert!(!colors_enabled(Auto, false, false, false, false), "pipe");
        assert!(colors_enabled(Auto, false, false, true, false), "forced");
        assert!(colors_enabled(Auto, true, false, false, false));
        assert!(colors_enabled(Always, false, true, false, true));
        assert!(!colors_enabled(Never, true, false, true, false));
    }

    #[test]
    fn plain_palette_adds_nothing() {
        assert_eq!(OFF.bold("x"), "x");
        assert_eq!(ON.red("x"), "\x1b[31mx\x1b[0m");
    }

    #[test]
    fn classification() {
        assert_eq!(classify("RESULTS"), Kind::Stage);
        assert_eq!(classify("AFTER FILTERING: 12"), Kind::Stage);
        assert_eq!(
            classify("STAGE 2: 4 MORE MIRRORS NEAR THE WINNERS"),
            Kind::Stage
        );
        assert_eq!(classify("VERIFIED 3 MIRRORS"), Kind::Good);
        assert_eq!(classify("REJECTED https://a/: too old"), Kind::Bad);
        assert_eq!(classify("RETRY 1/3 https://a/: timeout"), Kind::Bad);
        assert_eq!(classify("[DE] 12.0 MB/s connect 20 ms"), Kind::Info);
        assert_eq!(classify("raven-mirrors 0.2.0 arch"), Kind::Info);
    }

    #[test]
    fn bars() {
        assert_eq!(bar(0.0, 4), "░░░░");
        assert_eq!(bar(1.0, 4), "████");
        assert_eq!(bar(0.5, 4), "██░░");
        assert_eq!(bar(f64::NAN, 4), "░░░░");
        assert_eq!(bar(7.0, 4), "████");
        assert_eq!(bar(-1.0, 4), "░░░░");
    }

    #[test]
    fn speeds() {
        assert_eq!(human_speed(25_400_000.0), "25.4 MB/s");
        assert_eq!(human_speed(800_000.0), "800 kB/s");
    }

    #[test]
    fn table_keeps_urls_whole_and_marks_the_best() {
        let rows = vec![
            ResultRow {
                speed: 20e6,
                connect_ms: 12,
                country: Some("DE".into()),
                score: Some(0.93),
                url: "https://a.example/archlinux/".into(),
            },
            ResultRow {
                speed: 5e6,
                connect_ms: 90,
                country: None,
                score: None,
                url: "https://b.example/archlinux/".into(),
            },
        ];
        let lines = results_table(&rows, OFF);
        assert_eq!(lines.len(), 3);
        assert!(lines[1].contains("20.0 MB/s") && lines[1].contains("██████████"));
        assert!(lines[2].contains("--") && lines[2].ends_with("https://b.example/archlinux/"));
        assert!(results_table(&rows, ON)[1].contains("\x1b[32m"));
    }
}
