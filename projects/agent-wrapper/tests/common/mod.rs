use std::ffi::OsStr;
use std::process::Command;

use assert_cmd::cargo::cargo_bin;

pub fn isolated(program: impl AsRef<OsStr>) -> Command {
    let mut command = Command::new(program);
    command.env_clear();
    command
}

pub fn wrapper() -> Command {
    isolated(cargo_bin!())
}
