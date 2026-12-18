//! All stdout output. Remote text is stripped of control characters first,
//! so a hostile mirror list cannot inject terminal escapes or extra lines.
use crate::ui::{self, ColorMode, Kind, Palette, ResultRow};
use std::io::{self, IsTerminal, Write};
use std::sync::Mutex;

pub fn sanitize(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() && c != '\t' { '?' } else { c })
        .collect()
}

struct Progress {
    title: String,
    done: usize,
    total: usize,
}

pub struct Console {
    prefix: String,
    comments: bool,
    comments_in_file: bool,
    file: Mutex<Vec<String>>,
    palette: Palette,
    /// Styled log on stderr; standard output then carries only the result.
    fancy: bool,
    stdout_tty: bool,
    progress: Mutex<Option<Progress>>,
}

const SPINNER: [&str; 8] = ["⠋", "⠙", "⠸", "⠴", "⠦", "⠇", "⠏", "⠋"];

impl Console {
    pub fn new(prefix: &str, comments: bool, comments_in_file: bool) -> Self {
        Self {
            prefix: prefix.to_string(),
            comments,
            comments_in_file,
            file: Mutex::default(),
            palette: Palette { on: false },
            fancy: false,
            stdout_tty: false,
            progress: Mutex::default(),
        }
    }

    /// Turns on the styled log when standard error is a terminal (or `--color always`).
    pub fn with_color(mut self, mode: ColorMode) -> Self {
        let stderr_tty = io::stderr().is_terminal();
        let on = ui::colors_enabled(
            mode,
            stderr_tty,
            std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()),
            std::env::var_os("CLICOLOR_FORCE").is_some_and(|v| !v.is_empty() && v != "0"),
            std::env::var("TERM").is_ok_and(|t| t == "dumb"),
        );
        self.palette = Palette { on };
        self.fancy = stderr_tty && mode != ColorMode::Never || mode == ColorMode::Always;
        self.stdout_tty = io::stdout().is_terminal();
        self
    }

    fn log(&self, text: &str) {
        let mut guard = self.progress.lock().ok();
        let mut err = io::stderr().lock();
        let active = guard.as_ref().is_some_and(|g| g.is_some());
        if active {
            let _ = write!(err, "\r\x1b[2K");
        }
        let _ = writeln!(err, "{text}");
        if let Some(Some(p)) = guard.as_deref() {
            let _ = write!(err, "{}", self.status_line(p));
        }
        let _ = err.flush();
        drop(guard.take());
    }

    fn status_line(&self, p: &Progress) -> String {
        let frame = SPINNER[p.done % SPINNER.len()];
        format!(
            "\r\x1b[2K  {} {} {}",
            self.palette.cyan(frame),
            p.title,
            self.palette.dim(&format!("{}/{}", p.done, p.total))
        )
    }

    /// Starts a live counter line (only in the styled log).
    pub fn begin(&self, title: &str, total: usize) {
        if !self.fancy || !self.comments || !self.palette.on {
            return;
        }
        if let Ok(mut g) = self.progress.lock() {
            *g = Some(Progress {
                title: sanitize(title),
                done: 0,
                total,
            });
        }
    }

    pub fn tick(&self) {
        if let Ok(mut g) = self.progress.lock()
            && let Some(p) = g.as_mut()
        {
            p.done += 1;
            let line = self.status_line(p);
            let mut err = io::stderr().lock();
            let _ = write!(err, "{line}");
            let _ = err.flush();
        }
    }

    pub fn end(&self) {
        if let Ok(mut g) = self.progress.lock()
            && g.take().is_some()
        {
            let mut err = io::stderr().lock();
            let _ = write!(err, "\r\x1b[2K");
            let _ = err.flush();
        }
    }

    /// One tested mirror: a green tick with speed, or a red cross with the reason.
    pub fn probe(&self, label: &str, outcome: Result<(f64, u128), &str>, url: &str) {
        let plain = match outcome {
            Ok((speed, ms)) => {
                format!("{label}{} connect {ms} ms -> {url}", ui::human_speed(speed))
            }
            Err(reason) => format!("{label}{reason} {url}"),
        };
        if !self.fancy {
            return self.comment(plain);
        }
        if self.comments {
            let p = self.palette;
            let line = match outcome {
                Ok((speed, ms)) => format!(
                    "  {} {:<10} {:>5}ms {} {}",
                    p.green("✓"),
                    ui::human_speed(speed),
                    ms,
                    p.dim(&sanitize(label.trim())),
                    sanitize(url)
                ),
                Err(reason) => format!(
                    "  {} {} {}",
                    p.red("✗"),
                    p.dim(&sanitize(reason)),
                    p.dim(&sanitize(url))
                ),
            };
            self.log(&line);
        }
        self.plain_to_file(&format!("{}{}", self.prefix, sanitize(&plain)));
    }

    /// The final table (styled log) or the plain numbered lines.
    pub fn results(&self, rows: &[ResultRow]) {
        if !self.fancy {
            for (i, r) in rows.iter().enumerate() {
                self.comment(format!(
                    "{:>3}. {} {}",
                    i + 1,
                    ui::human_speed(r.speed),
                    r.url
                ));
            }
            return;
        }
        self.end();
        if self.comments {
            self.log("");
            for line in ui::results_table(rows, self.palette) {
                self.log(&format!("  {line}"));
            }
            self.log("");
        }
        for (i, r) in rows.iter().enumerate() {
            let line = format!(
                "{}{:>3}. {} {}",
                self.prefix,
                i + 1,
                ui::human_speed(r.speed),
                sanitize(&r.url)
            );
            self.plain_to_file(&line);
            if !self.stdout_tty {
                Self::print(&line);
            }
        }
    }

    fn plain_to_file(&self, line: &str) {
        if self.comments_in_file {
            self.keep(line.to_string());
        }
    }

    fn print(line: &str) {
        if let Err(e) = writeln!(io::stdout().lock(), "{line}") {
            // `raven-mirrors ... | head` closes the pipe; that is not a failure.
            if e.kind() == io::ErrorKind::BrokenPipe {
                std::process::exit(0);
            }
        }
    }

    fn keep(&self, line: String) {
        if let Ok(mut file) = self.file.lock() {
            file.push(line);
        }
    }

    pub fn comment(&self, message: impl AsRef<str>) {
        if !self.comments {
            return;
        }
        let text = sanitize(message.as_ref());
        let line = format!("{}{text}", self.prefix);
        if self.fancy {
            let p = self.palette;
            let styled = match ui::classify(&text) {
                Kind::Stage => format!("\n{} {}", p.cyan("▸"), p.bold(&text)),
                Kind::Good => format!("  {} {}", p.green("✓"), text),
                Kind::Bad => format!("  {} {}", p.yellow("!"), p.yellow(&text)),
                Kind::Info => format!("  {}", p.dim(&text)),
            };
            self.log(&styled);
            if !self.stdout_tty {
                Self::print(&line);
            }
        } else {
            Self::print(&line);
        }
        if self.comments_in_file {
            self.keep(line);
        }
    }

    pub fn mirror(&self, line: String) {
        let line = sanitize(&line);
        Self::print(&line);
        self.keep(line);
    }

    pub fn file_contents(&self) -> String {
        let mut text = self.file.lock().map(|f| f.join("\n")).unwrap_or_default();
        text.push('\n');
        text
    }
}
