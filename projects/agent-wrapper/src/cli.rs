use std::ffi::OsString;
use std::path::PathBuf;

use clap::{CommandFactory, Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "agent-wrapper",
    version,
    propagate_version = true,
    about = "Launch coding agents from named profiles"
)]
pub struct Cli {
    /// Path to the config file (default: XDG config dir)
    #[arg(long, global = true, value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// Launch with only the profile's declared env, resolving the binary via the
    /// inherited PATH first (overrides the profile's `clean`)
    #[arg(long, global = true, conflicts_with = "no_clean")]
    pub clean: bool,

    /// Inherit the parent environment even if the profile sets `clean: true`
    #[arg(long, global = true)]
    pub no_clean: bool,

    #[command(subcommand)]
    pub verb: Option<Verb>,
}

#[derive(Debug, Subcommand)]
pub enum Verb {
    /// Write an annotated example config
    Init {
        /// Overwrite an existing config
        #[arg(long)]
        force: bool,
    },
    /// List profiles sorted by name, as a `name  agent_type  command  extends` table or JSON
    #[command(visible_alias = "ls")]
    List {
        /// Only show profiles with this `agent_type` (unset profiles are `none`)
        #[arg(long, value_name = "AGENT_TYPE")]
        r#type: Option<String>,
        /// Print the rows as a JSON array of objects, with unset values as `null`
        #[arg(long)]
        json: bool,
    },
    /// Print the resolved config file path
    Path,
    /// Print the command and env a profile would run, shell-quoted or as JSON; no exec
    Show {
        /// Profile to dry-run
        profile: String,
        /// Print the env, command, args, and parent as a JSON object
        #[arg(long)]
        json: bool,
        /// Pass-through args to render after the profile's own args (accepts a
        /// leading `--` separator, which clap consumes)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<OsString>,
    },
    /// Print version information
    Version,
    /// Launch a profile by name, even one that shadows a reserved verb
    Run {
        /// Profile to launch (reaches any profile, reserved-verb names included)
        profile: String,
        /// Pass-through args forwarded to the agent after the profile's own args
        /// (accepts a leading `--` separator, which clap consumes)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        rest: Vec<OsString>,
    },
    #[command(external_subcommand)]
    Profile(Vec<OsString>),
}

pub const RESERVED_VERBS: &[&str] = &[
    "help", "init", "list", "ls", "path", "run", "show", "version",
];

pub fn is_reserved_verb(name: &str) -> bool {
    RESERVED_VERBS.contains(&name)
}

pub fn version_text() -> String {
    Cli::command().render_version()
}

pub fn usage_text() -> String {
    Cli::command().render_help().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_verbs_match_named_subcommands() {
        use std::collections::BTreeSet;

        let mut command = Cli::command();
        // clap adds its own `help` subcommand here.
        command.build();
        let mut subcommands: BTreeSet<&str> = BTreeSet::new();
        for sub in command.get_subcommands() {
            subcommands.insert(sub.get_name());
            subcommands.extend(sub.get_visible_aliases());
        }
        let reserved: BTreeSet<&str> = RESERVED_VERBS.iter().copied().collect();

        assert_eq!(
            subcommands, reserved,
            "RESERVED_VERBS must equal the parser's named subcommands and their \
             visible aliases (missing entries let a verb become shadowable; \
             stale entries make shadow_warnings flag a nonexistent verb)"
        );
    }
}
