#![cfg(unix)]

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

use agent_wrapper::{Config, ConfigError, Env, LaunchPlan, config_path};
use serde_json::{Value, json};
use tempfile::TempDir;

const CONFIG: &str = r#"
profiles:
  claude:
    command: claude
    args: ["--model", "opus"]
    env:
      MAX_THINKING_TOKENS: 4096
    agent_type: claude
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
printf 'PROGRAM:%s\n' "$0"
for arg in "$@"; do printf 'ARG:%s\n' "$arg"; done
printf 'MAX_THINKING_TOKENS:%s\n' "$MAX_THINKING_TOKENS"
printf 'INHERITED:%s\n' "$INHERITED"
"#;

struct Setup {
    dir: TempDir,
    env: Env,
}

impl Setup {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let claude = bin.join("claude");
        fs::write(&claude, REPORT_LAUNCH).unwrap();
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o755)).unwrap();

        let config = dir.path().join("agent-wrapper/config.yaml");
        fs::create_dir(config.parent().unwrap()).unwrap();
        fs::write(config, CONFIG).unwrap();

        let env = Env::from([
            ("XDG_CONFIG_HOME".into(), dir.path().into()),
            ("PATH".into(), bin.into()),
            ("INHERITED".into(), OsString::from_vec(vec![b'v', 0xff])),
        ]);
        Self { dir, env }
    }

    fn claude(&self) -> PathBuf {
        self.dir.path().join("bin/claude")
    }

    fn config(&self) -> Config {
        Config::load(&config_path(&self.env).unwrap()).unwrap()
    }

    fn plan(&self, profile: &str, extra_args: &[OsString]) -> LaunchPlan {
        self.config().profiles()[profile].launch_plan(extra_args, &self.env)
    }

    fn cli(&self, args: &[&OsStr]) -> Vec<u8> {
        let output = Command::new(env!("CARGO_BIN_EXE_agent-wrapper"))
            .args(args)
            .env_clear()
            .envs(&self.env)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        output.stdout
    }

    fn cli_json(&self, args: &[&str]) -> Value {
        let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
        serde_json::from_slice(&self.cli(&args)).unwrap()
    }
}

#[test]
fn a_plan_adds_the_profile_env_and_the_extra_args() {
    let setup = Setup::new();

    let plan = setup.plan("claude-continue", &["fix the build".into()]);

    assert_eq!(plan.command, "claude");
    assert_eq!(
        plan.args,
        ["--model", "opus", "--continue", "fix the build"]
    );
    let mut env = setup.env.clone();
    env.insert("MAX_THINKING_TOKENS".into(), "8192".into());
    assert_eq!(plan.env, env);
}

#[test]
fn a_clean_plan_has_only_the_caller_path_and_the_profile_env() {
    let setup = Setup::new();

    let plan = setup.plan("claude-clean", &[]);

    assert_eq!(plan.command, "claude");
    assert_eq!(
        plan.env,
        Env::from([
            ("MAX_THINKING_TOKENS".into(), "4096".into()),
            ("PATH".into(), setup.dir.path().join("bin").into()),
        ])
    );
}

#[test]
fn a_clean_plan_has_no_path_when_the_caller_has_none() {
    let mut setup = Setup::new();
    setup.env.remove(OsStr::new("PATH"));

    let plan = setup.plan("claude-clean", &[]);

    assert_eq!(
        plan.env,
        Env::from([("MAX_THINKING_TOKENS".into(), "4096".into())])
    );
}

#[test]
fn a_caller_can_change_clean_for_one_launch() {
    let setup = Setup::new();
    let mut profile = setup.config().profiles()["claude-clean"].clone();
    profile.clean = false;

    let plan = profile.launch_plan(&[], &setup.env);

    assert_eq!(plan.command, "claude");
    assert_eq!(
        plan.env.get(OsStr::new("INHERITED")),
        setup.env.get(OsStr::new("INHERITED")),
        "only a launch that is not clean keeps the caller's other variables"
    );
}

#[test]
fn the_library_starts_the_same_process_as_the_cli() {
    let setup = Setup::new();
    let not_utf8 = OsString::from_vec(vec![b'a', 0xfe]);

    let mut cli_outputs = Vec::new();
    for profile in ["claude", "claude-continue", "claude-clean"] {
        let from_library = setup
            .plan(profile, std::slice::from_ref(&not_utf8))
            .to_command()
            .output()
            .unwrap();
        assert!(
            from_library.status.success(),
            "{profile}: the library launch should succeed"
        );
        let from_cli = setup.cli(&[OsStr::new(profile), &not_utf8]);

        assert_eq!(from_library.stdout, from_cli, "{profile}");
        cli_outputs.push((profile, from_cli));
    }

    let expected = [
        format!("PROGRAM:{}\n", setup.claude().display()).as_bytes(),
        b"ARG:--model\nARG:opus\nARG:--continue\nARG:a\xfe\n",
        b"MAX_THINKING_TOKENS:8192\nINHERITED:v\xff\n",
    ]
    .concat();
    let (_, continuing) = cli_outputs
        .iter()
        .find(|(name, _)| *name == "claude-continue")
        .unwrap();
    assert_eq!(*continuing, expected, "claude-continue");
}

#[test]
fn list_json_reports_the_profiles_in_the_config_file() {
    let setup = Setup::new();

    assert_eq!(
        setup.cli_json(&["list", "--json"]),
        json!([
            {"name": "claude", "agent_type": "claude", "command": "claude", "extends": null},
            {"name": "claude-clean", "agent_type": "claude", "command": "claude", "extends": "claude"},
            {"name": "claude-continue", "agent_type": "claude", "command": "claude", "extends": "claude"},
        ])
    );
}

#[test]
fn a_missing_config_is_a_read_error_that_names_the_path() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("missing/config.yaml");

    let err = Config::load(path.as_path()).unwrap_err();

    let ConfigError::Read {
        path: named,
        source,
    } = &err
    else {
        panic!("expected a read error, got {err:?}");
    };
    assert_eq!(named, &path);
    assert_eq!(source.kind(), ErrorKind::NotFound);
    assert_eq!(
        err.to_string(),
        format!("no config found at {}", path.display())
    );
}

#[test]
fn an_environment_without_a_home_has_no_config_path() {
    let err = config_path(&Env::new()).unwrap_err();

    assert!(matches!(err, ConfigError::NoLocation), "{err:?}");
}

#[test]
fn debug_output_names_env_variables_without_their_values() {
    let mut setup = Setup::new();
    let config = "profiles:\n  p:\n    command: claude\n    env:\n      API_KEY: profile-secret\n"
        .parse::<Config>()
        .unwrap();
    setup.env.insert("TOKEN".into(), "inherited-secret".into());
    let plan = config.profiles()["p"].launch_plan(&[], &setup.env);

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
