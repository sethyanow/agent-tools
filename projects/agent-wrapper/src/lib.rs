//! Launch coding agents from named profiles.
//!
//! [`Config::load`] reads the profiles once. [`Profile::launch_plan`] then gives
//! the exact process a profile starts, as the `agent-wrapper` command would
//! start it. No `agent-wrapper` binary is needed.
//!
//! ```no_run
//! use agent_wrapper::{Config, Env, config_path};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let env: Env = std::env::vars_os().collect();
//! let config = Config::load(&config_path(&env)?)?;
//!
//! for (name, profile) in config.profiles() {
//!     println!("{name} runs {}", profile.command);
//! }
//!
//! if let Some(profile) = config.profiles().get("claude") {
//!     let plan = profile.launch_plan(&["--continue".into()], &env);
//!     plan.to_command().spawn()?.wait()?;
//! }
//! # Ok(())
//! # }
//! ```

mod config;
mod launch;

use std::collections::BTreeMap;
use std::ffi::OsString;

pub use config::{Config, ConfigError, Profile, config_path};
pub use launch::LaunchPlan;

/// A process environment. Names and values keep their bytes, so neither has to
/// be UTF-8.
pub type Env = BTreeMap<OsString, OsString>;
