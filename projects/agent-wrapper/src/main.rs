#[cfg(unix)]
mod cli;
#[cfg(unix)]
mod init;
#[cfg(unix)]
mod resolve;
#[cfg(unix)]
mod shell;

#[cfg(not(unix))]
fn main() {
    eprintln!("agent-wrapper requires a Unix-like operating system");
    std::process::exit(1);
}

#[cfg(unix)]
fn main() {
    use std::io::{ErrorKind, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::process::CommandExt;
    use std::process::exit;

    use agent_wrapper::Config;
    use resolve::{EXIT_FAILURE, EXIT_USAGE, Outcome, resolve};

    // `args()` and `vars()` panic on input that is not UTF-8.
    let outcome = resolve(std::env::args_os(), std::env::vars_os(), Config::load);

    match outcome {
        Outcome::Output(text) => {
            if !text.is_empty() {
                // `println!` panics when the reader closes the pipe early.
                let mut stdout = std::io::stdout().lock();
                let written = writeln!(stdout, "{text}").and_then(|()| stdout.flush());
                if let Err(err) = written {
                    if err.kind() != ErrorKind::BrokenPipe {
                        eprintln!("cannot write to stdout: {err}");
                        exit(EXIT_FAILURE);
                    }
                }
            }
        }
        Outcome::WriteFile {
            path,
            contents,
            force,
            custom_path,
        } => {
            // A file in place of a parent folder also reports `AlreadyExists`,
            // which `--force` cannot fix.
            if let Some(parent) = path.parent() {
                if let Err(err) = std::fs::create_dir_all(parent) {
                    eprintln!("cannot write config to {}: {err}", path.display());
                    exit(EXIT_FAILURE);
                }
            }
            let write = || -> std::io::Result<()> {
                let mut options = std::fs::OpenOptions::new();
                options.write(true).mode(0o600);
                if force {
                    options.create(true).truncate(true);
                } else {
                    options.create_new(true);
                }
                options.open(&path)?.write_all(contents.as_bytes())
            };
            if let Err(err) = write() {
                if err.kind() == ErrorKind::AlreadyExists {
                    eprintln!("{}", resolve::config_exists_message(&path, custom_path));
                    exit(EXIT_USAGE);
                }
                eprintln!("cannot write config to {}: {err}", path.display());
                exit(EXIT_FAILURE);
            }
            eprintln!("wrote example config to {}", path.display());
        }
        Outcome::Error { message, code } => {
            eprintln!("{message}");
            exit(code);
        }
        Outcome::Launch { plan, warnings } => {
            for warning in &warnings {
                eprintln!("{warning}");
            }
            let err = plan.to_command().exec();
            let code = if err.kind() == ErrorKind::NotFound {
                127
            } else {
                126
            };
            eprintln!(
                "agent-wrapper: failed to exec '{}': {err}",
                plan.command.to_string_lossy()
            );
            exit(code);
        }
    }
}
