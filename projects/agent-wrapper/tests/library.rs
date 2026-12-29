#![cfg(unix)]

mod common;
mod scripts;

use std::ffi::{OsStr, OsString};
use std::io::ErrorKind;
use std::os::unix::ffi::OsStringExt;
use std::{fs, io};

use agent_wrapper::{Config, ConfigError, Env, config_path};
use assert_cmd::prelude::OutputAssertExt;
use common::wrapper;
use scripts::write_executable;
use serde_json::{Value, json};
use tempfile::TempDir;

const CONFIG: &str = r#"
profiles:
  claude:
    command: report-launch
    args: ["--model", "opus"]
    env:
      MAX_THINKING_TOKENS: 4096
    agent_type: chat
  claude-continue:
    extends: claude
    append_args: ["--continue"]
    env:
      MAX_THINKING_TOKENS: 8192
  claude-clean:
    extends: claude
    clean: true
"#;

const REPORT_LAUNCH: &str = r#"#!/bin/sh
for arg in "$@"; do printf 'ARG:%s\n' "$arg"; done
printf 'MAX_THINKING_TOKENS:%s\n' "$MAX_THINKING_TOKENS"
printf 'INHERITED:%s\n' "$INHERITED"
"#;

fn config() -> Config {
    CONFIG.parse().expect("valid launch profiles")
}

fn config_dir() -> io::Result<TempDir> {
    let dir = TempDir::new()?;
    let folder = dir.path().join("agent-wrapper");
    fs::create_dir(&folder)?;
    fs::write(folder.join("config.yaml"), CONFIG)?;
    Ok(dir)
}

#[test]
fn a_plan_adds_the_profile_env_and_the_extra_args() {
    let env = Env::from([
        ("INHERITED".into(), "keep".into()),
        ("MAX_THINKING_TOKENS".into(), "4096".into()),
    ]);
    let plan = config().profiles()["claude-continue"].launch_plan(&["fix the build".into()], &env);

    assert_eq!(plan.command, "report-launch");
    assert_eq!(
        plan.args,
        ["--model", "opus", "--continue", "fix the build"]
    );
    assert_eq!(
        plan.env,
        Env::from([
            ("INHERITED".into(), "keep".into()),
            ("MAX_THINKING_TOKENS".into(), "8192".into()),
        ])
    );
}

#[test]
fn a_clean_plan_has_only_the_caller_path_and_the_profile_env() {
    let env = Env::from([
        ("PATH".into(), "bin".into()),
        ("INHERITED".into(), "drop".into()),
    ]);
    let plan = config().profiles()["claude-clean"].launch_plan(&[], &env);

    assert_eq!(
        plan.env,
        Env::from([
            ("MAX_THINKING_TOKENS".into(), "4096".into()),
            ("PATH".into(), "bin".into()),
        ])
    );
}

#[test]
fn a_clean_plan_has_no_path_when_the_caller_has_none() {
    let env = Env::from([("INHERITED".into(), "drop".into())]);
    let plan = config().profiles()["claude-clean"].launch_plan(&[], &env);

    assert_eq!(
        plan.env,
        Env::from([("MAX_THINKING_TOKENS".into(), "4096".into())])
    );
}

#[test]
fn a_caller_can_change_clean_for_one_launch() {
    let env = Env::from([("INHERITED".into(), "keep".into())]);
    let mut profile = config().profiles()["claude-clean"].clone();
    profile.clean = false;

    let plan = profile.launch_plan(&[], &env);

    assert_eq!(
        plan.env.get(OsStr::new("INHERITED")),
        Some(&OsString::from("keep"))
    );
}

#[test]
fn the_library_starts_the_same_process_as_the_cli() -> Result<(), Box<dyn std::error::Error>> {
    let dir = config_dir()?;
    let bin = dir.path().join("bin");
    fs::create_dir(&bin)?;
    write_executable(&bin, "report-launch", REPORT_LAUNCH)?;

    let env = Env::from([
        ("XDG_CONFIG_HOME".into(), dir.path().into()),
        ("PATH".into(), "bin".into()),
        ("INHERITED".into(), OsString::from_vec(vec![b'v', 0xff])),
    ]);
    let config = Config::load(&config_path(&env)?)?;
    let extra = OsString::from_vec(vec![b'a', 0xfe]);

    let cases: [(&str, &[u8]); 3] = [
        ("claude", b"ARG:--model\nARG:opus\nARG:a\xfe\nMAX_THINKING_TOKENS:4096\nINHERITED:v\xff\n"),
        ("claude-continue", b"ARG:--model\nARG:opus\nARG:--continue\nARG:a\xfe\nMAX_THINKING_TOKENS:8192\nINHERITED:v\xff\n"),
        ("claude-clean", b"ARG:--model\nARG:opus\nARG:a\xfe\nMAX_THINKING_TOKENS:4096\nINHERITED:\n"),
    ];
    for (profile, expected) in cases {
        config.profiles()[profile]
            .launch_plan(std::slice::from_ref(&extra), &env)
            .to_command()
            .current_dir(dir.path())
            .assert()
            .append_context("profile", profile)
            .success()
            .stdout(expected);
        wrapper()
            .current_dir(dir.path())
            .envs(&env)
            .arg(profile)
            .arg(&extra)
            .assert()
            .success()
            .stdout(expected);
    }
    Ok(())
}

#[test]
fn list_json_reports_the_profiles_in_the_config_file() -> io::Result<()> {
    let dir = config_dir()?;
    let list = wrapper()
        .env("XDG_CONFIG_HOME", dir.path())
        .args(["list", "--json"])
        .assert()
        .success();

    assert_eq!(
        serde_json::from_slice::<Value>(&list.get_output().stdout)?,
        json!([
            {"name": "claude", "agent_type": "chat", "command": "report-launch", "extends": null},
            {"name": "claude-clean", "agent_type": "chat", "command": "report-launch", "extends": "claude"},
            {"name": "claude-continue", "agent_type": "chat", "command": "report-launch", "extends": "claude"},
        ])
    );
    Ok(())
}

#[test]
fn a_missing_config_is_a_read_error_that_names_the_path() -> io::Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("missing/config.yaml");

    let err = Config::load(&path).expect_err("missing config should fail to load");

    let ConfigError::Read {
        path: named,
        source,
    } = &err
    else {
        panic!("expected a read error, got {err:?}");
    };
    assert_eq!(named, &path);
    assert_eq!(source.kind(), ErrorKind::NotFound);
    assert!(
        err.to_string().contains(path.to_string_lossy().as_ref()),
        "{err}"
    );
    Ok(())
}

#[test]
fn an_environment_without_a_home_has_no_config_path() {
    let err = config_path(&Env::new()).expect_err("no default config path without a home");

    assert!(matches!(err, ConfigError::NoLocation), "{err:?}");
}

#[test]
fn debug_output_names_env_variables_without_their_values() {
    let env = Env::from([("TOKEN".into(), "inherited-secret".into())]);
    let config = "profiles:\n  p:\n    command: claude\n    env:\n      API_KEY: profile-secret\n"
        .parse::<Config>()
        .expect("valid profile with an API key");
    let plan = config.profiles()["p"].launch_plan(&[], &env);

    let config_debug = format!("{config:?}");
    let plan_debug = format!("{plan:?}");

    assert!(config_debug.contains("API_KEY"), "{config_debug}");
    assert!(
        plan_debug.contains("API_KEY") && plan_debug.contains("TOKEN"),
        "{plan_debug}"
    );
    assert!(
        !config_debug.contains("secret") && !plan_debug.contains("secret"),
        "{config_debug} {plan_debug}"
    );
}
