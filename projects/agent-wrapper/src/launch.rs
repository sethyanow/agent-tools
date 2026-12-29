use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Env, Profile};

/// The process a profile starts.
///
/// `Debug` prints the names in `env` and leaves out their values, which can be
/// secrets.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LaunchPlan {
    /// The program to run, as the profile writes it. For a clean profile, a bare
    /// name becomes the path found on the caller's `PATH`, if there is one.
    pub command: OsString,
    /// The profile's arguments, followed by the caller's.
    pub args: Vec<OsString>,
    /// The whole environment of the process. It inherits nothing else.
    pub env: Env,
}

impl LaunchPlan {
    /// A [`Command`] that runs this plan with exactly its environment.
    ///
    /// `Debug` on the returned `Command` prints the values in `env`.
    #[must_use]
    pub fn to_command(&self) -> Command {
        let mut command = Command::new(&self.command);
        command.args(&self.args).env_clear().envs(&self.env);
        command
    }
}

impl fmt::Debug for LaunchPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LaunchPlan")
            .field("command", &self.command)
            .field("args", &self.args)
            .field("env", &self.env.keys().collect::<BTreeSet<_>>())
            .finish()
    }
}

impl Profile {
    /// Plan a launch from a caller whose environment is `env`.
    ///
    /// `extra_args` go after the profile's own arguments. The process gets
    /// `env` with the profile's variables on top, or only the profile's
    /// variables when the profile is [`clean`](Self::clean).
    ///
    /// A clean profile's command is looked up now. Relative `PATH` entries start
    /// at the current directory of the calling process.
    #[must_use]
    pub fn launch_plan(&self, extra_args: &[OsString], env: &Env) -> LaunchPlan {
        let command = if self.clean {
            find_command(&self.command, env.get(OsStr::new("PATH")))
        } else {
            None
        };
        let mut plan_env = if self.clean { Env::new() } else { env.clone() };
        plan_env.extend(
            self.env
                .iter()
                .map(|(name, value)| (name.into(), value.into())),
        );

        LaunchPlan {
            command: command.map_or_else(|| OsString::from(&self.command), PathBuf::into_os_string),
            args: self
                .args
                .iter()
                .map(OsString::from)
                .chain(extra_args.iter().cloned())
                .collect(),
            env: plan_env,
        }
    }
}

fn find_command(command: &str, path: Option<&OsString>) -> Option<PathBuf> {
    if command.contains('/') {
        return Some(PathBuf::from(command)).filter(|path| is_executable(path));
    }
    let cwd = std::env::current_dir().ok();
    std::env::split_paths(path?)
        .filter_map(|dir| {
            // POSIX reads an empty PATH entry as the current directory.
            if dir.as_os_str().is_empty() {
                Some(cwd.as_ref()?.join(".").join(command))
            } else if dir.is_absolute() {
                Some(dir.join(command))
            } else {
                Some(cwd.as_ref()?.join(dir).join(command))
            }
        })
        .find(|candidate| is_executable(candidate))
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    path.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}
