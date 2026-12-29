use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::iter;
use std::path::{Path, PathBuf};

use agent_wrapper::{Config, ConfigError, Env, LaunchPlan, Profile, config_path};
use clap::Parser;
use serde::Serialize;

use crate::cli::{self, Cli, Verb};
use crate::init;
use crate::shell;

pub const EXIT_FAILURE: i32 = 1;
pub const EXIT_USAGE: i32 = 2;

#[derive(Debug)]
pub enum Outcome {
    Launch {
        plan: LaunchPlan,
        warnings: Vec<String>,
    },
    Output(String),
    WriteFile {
        path: PathBuf,
        contents: String,
        force: bool,
        custom_path: bool,
    },
    Error {
        message: String,
        code: i32,
    },
}

fn usage_error(message: String) -> Outcome {
    Outcome::Error {
        message,
        code: EXIT_USAGE,
    }
}

fn is_missing(err: &ConfigError) -> bool {
    matches!(err, ConfigError::Read { source, .. } if source.kind() == ErrorKind::NotFound)
}

fn init_command(config_flag: Option<&Path>) -> Option<String> {
    match config_flag {
        Some(path) => path
            .to_str()
            .map(|path| format!("agent-wrapper --config={} init", shell::quote(path))),
        None => Some("agent-wrapper init".to_string()),
    }
}

pub fn config_exists_message(path: &Path, custom_path: bool) -> String {
    let base = format!("config already exists at {}", path.display());
    match init_command(custom_path.then_some(path)) {
        Some(command) => format!("{base}\nuse `{command} --force` to overwrite it"),
        None => base,
    }
}

struct ConfigSource<'a, L> {
    flag: Option<PathBuf>,
    env: &'a Env,
    load: L,
}

impl<L> ConfigSource<'_, L>
where
    L: FnOnce(&Path) -> Result<Config, ConfigError>,
{
    fn locate(self) -> Result<(PathBuf, L), Outcome> {
        match self.flag.map_or_else(|| config_path(self.env), Ok) {
            Ok(path) => Ok((path, self.load)),
            Err(err) => Err(usage_error(format!("{err}; pass --config <PATH>"))),
        }
    }

    fn load(self) -> Result<Config, Outcome> {
        let init_command = init_command(self.flag.as_deref());
        let (path, load) = self.locate()?;
        load(&path).map_err(|err| {
            let advice = match (&err, &init_command) {
                (err, Some(command)) if is_missing(err) => {
                    format!("\nrun `{command}` to create one")
                }
                _ => String::new(),
            };
            usage_error(format!("{err}{advice}"))
        })
    }
}

pub fn resolve(
    argv: impl IntoIterator<Item = OsString>,
    env: impl IntoIterator<Item = (OsString, OsString)>,
    load_config: impl FnOnce(&Path) -> Result<Config, ConfigError>,
) -> Outcome {
    let env: Env = env.into_iter().collect();
    let mut argv: Vec<OsString> = argv.into_iter().collect();

    reroute_help_flags(&mut argv);

    let cli = match Cli::try_parse_from(argv) {
        Ok(cli) => cli,
        Err(err) => return clap_error_outcome(&err),
    };

    let clean_override = match (cli.clean, cli.no_clean) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    };

    let source = ConfigSource {
        flag: cli.config,
        env: &env,
        load: load_config,
    };

    let outcome = match cli.verb {
        Some(Verb::Version) => Ok(Outcome::Output(cli::version_text())),
        Some(Verb::Path) => source
            .locate()
            .map(|(path, _)| Outcome::Output(path.display().to_string())),
        Some(Verb::List { r#type, json }) => list_profiles(r#type.as_deref(), json, source),
        Some(Verb::Show {
            profile,
            json,
            rest,
        }) => show_profile(&profile, &rest, clean_override, json, source),
        Some(Verb::Init { force }) => init_config(force, source),
        Some(Verb::Run { profile, rest }) => {
            launch_profile(&profile, &rest, clean_override, source)
        }
        Some(Verb::Profile(words)) => match words.split_first() {
            Some((profile, rest)) => match profile.to_str() {
                Some(profile) => launch_profile(
                    profile,
                    pass_through_after_separator(rest),
                    clean_override,
                    source,
                ),
                None => Err(usage_error(format!(
                    "invalid profile name {}: not valid UTF-8",
                    profile.to_string_lossy()
                ))),
            },
            None => bare_usage(source),
        },
        None => bare_usage(source),
    };
    outcome.unwrap_or_else(|error| error)
}

// clap's `trailing_var_arg` drops the separator, but its external subcommand
// keeps it.
fn pass_through_after_separator(rest: &[OsString]) -> &[OsString] {
    match rest.split_first() {
        Some((first, tail)) if first == "--" => tail,
        _ => rest,
    }
}

// clap's built-in `help` takes only subcommand names, so `help --help` fails.
fn reroute_help_flags(argv: &mut Vec<OsString>) {
    let mut i = 1;
    while let Some(word) = argv.get(i) {
        if word == "--config" {
            i += 2;
        } else if starts_with(word, "--config=") {
            i += 1;
        } else {
            break;
        }
    }
    let is_help = argv.get(i).is_some_and(|word| word == "help");
    let rest_all_flags = argv
        .get(i + 1..)
        .is_some_and(|rest| !rest.is_empty() && rest.iter().all(|word| starts_with(word, "-")));
    if is_help && rest_all_flags {
        argv.remove(i);
    }
}

fn starts_with(word: &OsStr, prefix: &str) -> bool {
    word.as_encoded_bytes().starts_with(prefix.as_bytes())
}

fn bare_usage(
    source: ConfigSource<impl FnOnce(&Path) -> Result<Config, ConfigError>>,
) -> Result<Outcome, Outcome> {
    let config = source.load()?;
    let profiles_section = if config.profiles().is_empty() {
        "Profiles: (none defined)".to_string()
    } else {
        let names: Vec<String> = config
            .profiles()
            .keys()
            .map(|name| format!("  {name}"))
            .collect();
        format!("Profiles:\n{}", names.join("\n"))
    };
    Ok(Outcome::Output(format!(
        "{}\n{profiles_section}",
        cli::usage_text()
    )))
}

fn column_width<'a>(header: &str, cells: impl Iterator<Item = &'a str>) -> usize {
    cells
        .map(|cell| cell.chars().count())
        .fold(header.chars().count(), usize::max)
}

fn list_row(cells: [&str; 4], widths: [usize; 3]) -> String {
    let [name, agent_type, command, extends] = cells;
    let [name_width, type_width, command_width] = widths;
    format!("{name:<name_width$}  {agent_type:<type_width$}  {command:<command_width$}  {extends}")
}

const UNSET: &str = "none";

#[derive(Serialize)]
struct ListRow<'a> {
    name: &'a str,
    agent_type: Option<&'a str>,
    command: &'a str,
    extends: Option<&'a str>,
}

fn list_profiles(
    type_filter: Option<&str>,
    json: bool,
    source: ConfigSource<impl FnOnce(&Path) -> Result<Config, ConfigError>>,
) -> Result<Outcome, Outcome> {
    let config = source.load()?;

    let rows: Vec<ListRow> = config
        .profiles()
        .iter()
        .map(|(name, profile)| ListRow {
            name,
            agent_type: profile.agent_type.as_deref(),
            command: &profile.command,
            extends: profile.extends.as_deref(),
        })
        .filter(|row| type_filter.is_none_or(|want| row.agent_type.unwrap_or(UNSET) == want))
        .collect();

    if json {
        json_output(&rows)
    } else {
        Ok(Outcome::Output(list_table(&rows)))
    }
}

fn list_table(rows: &[ListRow]) -> String {
    let headers = ["name", "agent_type", "command", "extends"];
    let cells: Vec<[&str; 4]> = rows
        .iter()
        .map(|row| {
            [
                row.name,
                row.agent_type.unwrap_or(UNSET),
                row.command,
                row.extends.unwrap_or(UNSET),
            ]
        })
        .collect();

    let widths =
        [0, 1, 2].map(|column| column_width(headers[column], cells.iter().map(|row| row[column])));

    let lines: Vec<String> = iter::once(list_row(headers, widths))
        .chain(cells.iter().map(|row| list_row(*row, widths)))
        .collect();

    lines.join("\n")
}

fn init_config(
    force: bool,
    source: ConfigSource<impl FnOnce(&Path) -> Result<Config, ConfigError>>,
) -> Result<Outcome, Outcome> {
    let custom_path = source.flag.is_some();
    let (path, load) = source.locate()?;
    if !force {
        match load(&path) {
            Err(err) if is_missing(&err) => {}
            Err(ConfigError::Read { source, .. }) => {
                return Err(usage_error(format!(
                    "cannot check for an existing config at {}: {source}",
                    path.display()
                )));
            }
            Ok(_) | Err(_) => return Err(usage_error(config_exists_message(&path, custom_path))),
        }
    }
    Ok(Outcome::WriteFile {
        path,
        contents: init::template().to_string(),
        force,
        custom_path,
    })
}

fn profile_to_launch(
    config: &Config,
    name: &str,
    clean_override: Option<bool>,
) -> Result<Profile, Outcome> {
    let mut profile = config
        .profiles()
        .get(name)
        .cloned()
        .ok_or_else(|| unknown_profile_error(name, config))?;
    profile.clean = clean_override.unwrap_or(profile.clean);
    Ok(profile)
}

fn launch_profile(
    name: &str,
    pass_through: &[OsString],
    clean_override: Option<bool>,
    source: ConfigSource<impl FnOnce(&Path) -> Result<Config, ConfigError>>,
) -> Result<Outcome, Outcome> {
    let env = source.env;
    let config = source.load()?;
    let profile = profile_to_launch(&config, name, clean_override)?;

    Ok(Outcome::Launch {
        plan: profile.launch_plan(pass_through, env),
        warnings: shadow_warnings(&config),
    })
}

#[derive(Serialize)]
struct DryRun<'a> {
    env: &'a BTreeMap<String, String>,
    command: String,
    args: Vec<String>,
    clean: bool,
    extends: Option<&'a str>,
}

fn show_profile(
    name: &str,
    pass_through: &[OsString],
    clean_override: Option<bool>,
    json: bool,
    source: ConfigSource<impl FnOnce(&Path) -> Result<Config, ConfigError>>,
) -> Result<Outcome, Outcome> {
    let env = source.env;
    let config = source.load()?;
    let profile = profile_to_launch(&config, name, clean_override)?;
    let plan = profile.launch_plan(pass_through, env);

    let dry_run = DryRun {
        env: &profile.env,
        command: plan.command.to_string_lossy().into_owned(),
        args: plan
            .args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
        clean: profile.clean,
        extends: profile.extends.as_deref(),
    };

    if json {
        return json_output(&dry_run);
    }
    if let Some(name) = dry_run
        .env
        .keys()
        .find(|name| !shell::is_variable_name(name))
    {
        return Err(show_error(&format!(
            "'{name}' is not a portable variable name"
        )));
    }
    if !dry_run.clean && dry_run.env.is_empty() {
        return Ok(Outcome::Output(command_line(&dry_run)));
    }
    let inherits_path = dry_run.clean
        && plan.env.contains_key(OsStr::new("PATH"))
        && !profile.env.contains_key("PATH");
    env_command_line(&dry_run, inherits_path).map(Outcome::Output)
}

fn show_error(reason: &str) -> Outcome {
    usage_error(format!(
        "cannot show this launch as a shell command: {reason}\n\
         use `show --json` to see the launch"
    ))
}

fn env_command_line(dry_run: &DryRun, inherits_path: bool) -> Result<String, Outcome> {
    // `env` takes every word with a `=` before the command as a variable, and
    // has no way to mark where the command starts.
    if dry_run.command.contains('=') {
        return Err(show_error(&format!(
            "`env` reads '{}' as a variable because of the '='",
            dry_run.command
        )));
    }
    // `command -p` finds `env` on the system default path even when the
    // caller's PATH is restricted, while passing the caller's PATH through.
    let mut words = vec!["command -p env".to_string()];
    if dry_run.clean {
        words.push("-i".to_string());
        if inherits_path {
            words.push(r#"PATH="$PATH""#.to_string());
        }
    }
    words.extend(
        dry_run
            .env
            .iter()
            .map(|(key, value)| format!("{key}={}", shell::quote(value))),
    );
    if dry_run.command.starts_with('-') && !inherits_path && dry_run.env.is_empty() {
        // GNU `env` treats a standalone `-` as `-i` even after `--`.
        if dry_run.command == "-" {
            return Err(show_error("`env` reads '-' as `-i`"));
        }
        words.push("--".to_string());
    }
    words.push(command_line(dry_run));
    Ok(words.join(" "))
}

fn command_line(dry_run: &DryRun) -> String {
    iter::once(&dry_run.command)
        .chain(&dry_run.args)
        .map(|word| shell::quote(word))
        .collect::<Vec<_>>()
        .join(" ")
}

fn json_output(value: &impl Serialize) -> Result<Outcome, Outcome> {
    serde_json::to_string_pretty(value)
        .map(Outcome::Output)
        .map_err(|err| Outcome::Error {
            message: format!("cannot write JSON: {err}"),
            code: EXIT_FAILURE,
        })
}

fn unknown_profile_error(profile: &str, config: &Config) -> Outcome {
    let available = if config.profiles().is_empty() {
        "no profiles defined".to_string()
    } else {
        let names: Vec<&str> = config.profiles().keys().map(String::as_str).collect();
        format!("available profiles: {}", names.join(", "))
    };
    usage_error(format!("unknown profile '{profile}'\n{available}"))
}

fn shadow_warnings(config: &Config) -> Vec<String> {
    config
        .profiles()
        .keys()
        .filter(|name| cli::is_reserved_verb(name))
        .map(|name| {
            format!(
                "warning: profile '{name}' shadows the reserved verb '{name}'; \
                 bare `agent-wrapper {name}` runs the built-in verb \
                 — use `agent-wrapper run {name}` to launch the profile"
            )
        })
        .collect()
}

// clap reports a help or version request as an error.
fn clap_error_outcome(err: &clap::Error) -> Outcome {
    use clap::error::ErrorKind;

    let text = err.render().to_string();
    match err.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => Outcome::Output(text),
        _ => usage_error(text),
    }
}

#[cfg(test)]
mod tests;
