use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::process::Command;

use crate::{Env, Profile};

/// The process a profile starts.
///
/// `Debug` prints the names in `env` and leaves out their values, which can be
/// secrets.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct LaunchPlan {
    /// The program to run, as the profile writes it. A bare name is looked up on
    /// the `PATH` in `env`.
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
    /// `env` with the profile's variables on top. When the profile is
    /// [`clean`](Self::clean), it gets nothing from `env` except `PATH`.
    #[must_use]
    pub fn launch_plan(&self, extra_args: &[OsString], env: &Env) -> LaunchPlan {
        let mut plan_env = if self.clean {
            env.get_key_value(OsStr::new("PATH"))
                .map(|(name, value)| Env::from([(name.clone(), value.clone())]))
                .unwrap_or_default()
        } else {
            env.clone()
        };
        plan_env.extend(
            self.env
                .iter()
                .map(|(name, value)| (name.into(), value.into())),
        );

        LaunchPlan {
            command: OsString::from(&self.command),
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
