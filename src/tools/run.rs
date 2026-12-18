//! Runs the subcommands that do not rank mirrors.
use super::{compare, completions, doctor, history_view, hook, import, lint, man, systemd};
use crate::error::{Error, Result};
use crate::targets::Command;
use std::io::Write;
use std::path::Path;

fn read(path: &Path) -> Result<String> {
    const LIMIT: u64 = 4 << 20;
    let file = std::fs::File::open(path)?;
    let mut text = String::new();
    std::io::Read::read_to_string(&mut std::io::Read::take(file, LIMIT + 1), &mut text)
        .map_err(|e| Error::Tool(format!("{}: {e}", path.display())))?;
    if text.len() as u64 > LIMIT {
        return Err(Error::Tool(format!("{}: file too large", path.display())));
    }
    Ok(text)
}

fn out(text: &str) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes())?;
    if !text.ends_with('\n') {
        stdout.write_all(b"\n")?;
    }
    Ok(())
}

/// The binary a unit or hook runs: the one named, else the one running now.
fn binary_path(given: &Option<String>) -> Result<String> {
    match given {
        Some(path) => Ok(path.clone()),
        None => std::env::current_exe()
            .map_err(|e| Error::Tool(format!("cannot find this binary: {e}")))
            .and_then(|p| {
                p.to_str()
                    .map(str::to_string)
                    .ok_or_else(|| Error::Tool("binary path is not UTF-8".into()))
            }),
    }
}

fn tool(e: super::ToolError) -> Error {
    Error::Tool(e.to_string())
}

fn report(plan: &[super::PlannedFile], dry_run: bool) {
    let verb = if dry_run { "would write" } else { "wrote" };
    for file in plan {
        eprintln!("{verb} {} ({} bytes)", file.path.display(), file.bytes);
    }
}

/// `None` means the command is not one of these tools.
pub fn run(command: &Command) -> Option<Result<()>> {
    Some(match command {
        Command::Doctor => {
            let checks = doctor::run(&doctor::Paths::system(None));
            out(&doctor::render(&checks)).and_then(|()| {
                if doctor::overall(&checks) == doctor::Status::Fail {
                    Err(Error::Tool("doctor found problems".into()))
                } else {
                    Ok(())
                }
            })
        }
        Command::Compare { old, new } => (|| {
            let result = compare::compare(&read(old)?, &read(new)?)
                .map_err(|e| Error::Tool(e.to_string()))?;
            if result.is_identical() {
                eprintln!("the two lists are identical");
                return Ok(());
            }
            out(&result.diff)?;
            eprintln!("{}", result.summary());
            Ok(())
        })(),
        Command::Lint { file, fix } => (|| {
            let text = read(file)?;
            if *fix {
                return out(&lint::fix(&text));
            }
            let findings = lint::lint(&text);
            for finding in &findings {
                out(&finding.render())?;
            }
            match lint::worst(&findings) {
                Some(lint::Severity::Error) => Err(Error::Tool("lint found errors".into())),
                _ => Ok(()),
            }
        })(),
        Command::Import {
            file,
            include_disabled,
        } => (|| {
            let imported = import::parse(&read(file)?, *include_disabled);
            eprintln!(
                "format: {:?}, {} servers, {} skipped",
                imported.format,
                imported.urls.len(),
                imported.skipped.len()
            );
            out(&import::render_servers(&imported.urls))
        })(),
        Command::Timer {
            distro,
            output,
            calendar,
            dir,
            dry_run,
            binary,
            extra,
        } => (|| {
            let mut spec = systemd::UnitSpec::new(distro, output);
            spec.binary = binary_path(binary)?;
            spec.calendar.clone_from(calendar);
            spec.extra_args.clone_from(extra);
            let plan = systemd::install(&spec, dir, *dry_run).map_err(tool)?;
            report(&plan, *dry_run);
            if !dry_run {
                eprintln!("enable it with: {}", systemd::activation_hint(&spec));
            }
            Ok(())
        })(),
        Command::Hook {
            distro,
            output,
            dir,
            dry_run,
            binary,
            extra,
        } => (|| {
            let mut spec = hook::HookSpec::new(distro, output);
            spec.binary = binary_path(binary)?;
            spec.extra_args.clone_from(extra);
            let plan = hook::install(&spec, dir, *dry_run).map_err(tool)?;
            report(&plan, *dry_run);
            Ok(())
        })(),
        Command::MergePacnew { list, dry_run } => (|| {
            let merged = hook::merge_pacnew_files(list, *dry_run).map_err(tool)?;
            if *dry_run {
                out(&merged.merged)?;
            } else {
                eprintln!(
                    "merged {} into {}",
                    merged.pacnew.display(),
                    merged.list.display()
                );
            }
            Ok(())
        })(),
        Command::History { limit } => out(&history_view::render(
            &crate::history::Store::load(),
            *limit,
            std::time::SystemTime::now(),
        )),
        Command::ConfigExample => out(&crate::config::schema::example()),
        Command::Completions { shell, install } => (|| {
            let shell = match shell {
                Some(shell) => *shell,
                None => std::env::var("SHELL")
                    .ok()
                    .and_then(|s| completions::detect_shell(&s))
                    .ok_or_else(|| Error::Tool("cannot tell the shell, name it".into()))?,
            };
            if !install {
                return out(&completions::generate_to_string(shell));
            }
            let dir = completions::system_directory(shell)
                .ok_or_else(|| Error::Tool(format!("{shell} has no system directory")))?;
            let name = completions::file_name(shell);
            let plan = super::install_files(
                &dir,
                &[(name, completions::generate_to_string(shell))],
                false,
            )
            .map_err(tool)?;
            report(&plan, false);
            Ok(())
        })(),
        Command::Man { write: Some(dir) } => (|| {
            let plan = man::write_pages(dir, false).map_err(tool)?;
            report(&plan, false);
            Ok(())
        })(),
        Command::Man { write: None } => man::main_page().map_err(tool).and_then(|page| out(&page)),
        _ => return None,
    })
}
