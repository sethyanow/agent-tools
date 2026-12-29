use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;

use agent_wrapper::{Config, ConfigError, LaunchPlan};
use serde_json::{Value, json};

use super::Outcome;

fn resolve(
    argv: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
    read_config: impl FnOnce(&Path) -> Result<String, io::Error>,
) -> Outcome {
    super::resolve(argv, env, |path| {
        read_config(path)
            .map_err(|source| ConfigError::Read {
                path: path.to_path_buf(),
                source,
            })?
            .parse::<Config>()
    })
}

fn argv(items: &[&str]) -> Vec<OsString> {
    items.iter().map(OsString::from).collect()
}

fn no_env() -> Vec<(OsString, OsString)> {
    Vec::new()
}

fn args_text(plan: &LaunchPlan) -> Vec<String> {
    plan.args
        .iter()
        .map(|arg| arg.to_str().expect("utf-8 arg").to_string())
        .collect()
}

fn env_text(plan: &LaunchPlan) -> Vec<(String, String)> {
    plan.env
        .iter()
        .map(|(k, v)| {
            (
                k.to_str().expect("utf-8 key").to_string(),
                v.to_str().expect("utf-8 value").to_string(),
            )
        })
        .collect()
}

fn no_config(_: &Path) -> Result<String, io::Error> {
    Err(io::ErrorKind::NotFound.into())
}

fn expect_output(outcome: Outcome) -> String {
    match outcome {
        Outcome::Output(text) => text,
        other => panic!("expected Outcome::Output, got {other:?}"),
    }
}

fn expect_error(outcome: Outcome) -> (String, i32) {
    match outcome {
        Outcome::Error { message, code } => (message, code),
        other => panic!("expected Outcome::Error, got {other:?}"),
    }
}

#[test]
fn version_flag_prints_crate_version() {
    for invocation in [
        &["agent-wrapper", "--version"][..],
        &["agent-wrapper", "-V"][..],
        &["agent-wrapper", "version"][..],
    ] {
        let outcome = resolve(argv(invocation), no_env(), no_config);
        let text = expect_output(outcome);
        assert!(
            text.contains(env!("CARGO_PKG_VERSION")),
            "{invocation:?} output should contain the crate version, got: {text}"
        );
    }
}

#[test]
fn help_prints_usage() {
    for invocation in [
        &["agent-wrapper", "--help"][..],
        &["agent-wrapper", "-h"][..],
        &["agent-wrapper", "help"][..],
    ] {
        let outcome = resolve(argv(invocation), no_env(), no_config);
        let text = expect_output(outcome);
        assert!(
            text.contains("Usage"),
            "{invocation:?} output should contain usage, got: {text}"
        );
    }
}

#[test]
fn version_and_help_flags_work_on_verbs() {
    for invocation in [
        &["agent-wrapper", "version", "-V"][..],
        &["agent-wrapper", "version", "--version"][..],
    ] {
        let outcome = resolve(argv(invocation), no_env(), no_config);
        let text = expect_output(outcome);
        assert!(
            text.contains(env!("CARGO_PKG_VERSION")),
            "{invocation:?} should print the version, got: {text}"
        );
    }
    for invocation in [
        &["agent-wrapper", "version", "-h"][..],
        &["agent-wrapper", "help", "--help"][..],
        &["agent-wrapper", "help", "-h"][..],
    ] {
        let outcome = resolve(argv(invocation), no_env(), no_config);
        let text = expect_output(outcome);
        assert!(
            text.contains("Usage"),
            "{invocation:?} should print usage, got: {text}"
        );
    }
}

#[test]
fn help_flags_after_global_config_print_usage() {
    for invocation in [
        &["agent-wrapper", "--config", "/c.yaml", "help", "--help"][..],
        &["agent-wrapper", "--config", "/c.yaml", "help", "-h"][..],
    ] {
        let outcome = resolve(argv(invocation), no_env(), no_config);
        let text = expect_output(outcome);
        assert!(
            text.contains("Usage"),
            "{invocation:?} should print usage, got: {text}"
        );
    }
}

#[test]
fn unknown_flag_is_usage_error() {
    let outcome = resolve(argv(&["agent-wrapper", "--bogus"]), no_env(), no_config);
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("--bogus") && message.contains("Usage"),
        "message should name the flag and show usage, got: {message}"
    );
}

#[test]
fn tokens_after_profile_are_forwarded_as_pass_through() {
    let outcome = resolve(
        argv(&["agent-wrapper", "claude", "--extra"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        args_text(&plan),
        vec![
            "--continue".to_string(),
            "arg two".to_string(),
            "--extra".to_string(),
        ],
        "trailing tokens should append after the configured args"
    );
}

fn requested_config_path(
    invocation: &[&str],
    env: Vec<(OsString, OsString)>,
) -> (Option<std::path::PathBuf>, Outcome) {
    let mut requested = None;
    let outcome = resolve(argv(invocation), env, |p: &Path| {
        requested = Some(p.to_path_buf());
        Err(io::ErrorKind::NotFound.into())
    });
    (requested, outcome)
}

fn env_of(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(k, v)| (OsString::from(k), OsString::from(v)))
        .collect()
}

#[test]
fn config_flag_overrides_config_location() {
    let (requested, _) = requested_config_path(
        &["agent-wrapper", "--config", "/tmp/custom.yaml", "myprofile"],
        env_of(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]),
    );
    assert_eq!(requested.as_deref(), Some(Path::new("/tmp/custom.yaml")));
}

#[test]
fn xdg_config_home_wins_over_home() {
    let (requested, _) = requested_config_path(
        &["agent-wrapper", "myprofile"],
        env_of(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]),
    );
    assert_eq!(
        requested.as_deref(),
        Some(Path::new("/x/agent-wrapper/config.yaml"))
    );
}

#[test]
fn empty_xdg_config_home_falls_back_to_home() {
    let (requested, _) = requested_config_path(
        &["agent-wrapper", "myprofile"],
        env_of(&[("XDG_CONFIG_HOME", ""), ("HOME", "/h")]),
    );
    assert_eq!(
        requested.as_deref(),
        Some(Path::new("/h/.config/agent-wrapper/config.yaml"))
    );
}

#[test]
fn relative_xdg_config_home_is_ignored() {
    // XDG spec: a non-absolute XDG_CONFIG_HOME is ignored.
    let (requested, _) = requested_config_path(
        &["agent-wrapper", "myprofile"],
        env_of(&[("XDG_CONFIG_HOME", "relcfg"), ("HOME", "/h")]),
    );
    assert_eq!(
        requested.as_deref(),
        Some(Path::new("/h/.config/agent-wrapper/config.yaml"))
    );
}

#[test]
fn missing_config_errors_pointing_at_init() {
    let (_, outcome) =
        requested_config_path(&["agent-wrapper", "myprofile"], env_of(&[("HOME", "/h")]));
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("/h/.config/agent-wrapper/config.yaml"),
        "message should name the missing path, got: {message}"
    );
    assert!(
        message.contains("init"),
        "message should point at init, got: {message}"
    );
}

#[test]
fn path_verb_prints_resolved_default_path() {
    let outcome = resolve(
        argv(&["agent-wrapper", "path"]),
        env_of(&[("HOME", "/h")]),
        no_config,
    );
    let text = expect_output(outcome);
    assert_eq!(text, "/h/.config/agent-wrapper/config.yaml");
}

#[test]
fn path_verb_honors_config_flag() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--config", "/tmp/custom.yaml", "path"]),
        env_of(&[("HOME", "/h")]),
        no_config,
    );
    assert_eq!(expect_output(outcome), "/tmp/custom.yaml");
}

#[test]
fn path_verb_honors_xdg_config_home() {
    let outcome = resolve(
        argv(&["agent-wrapper", "path"]),
        env_of(&[("XDG_CONFIG_HOME", "/x"), ("HOME", "/h")]),
        no_config,
    );
    assert_eq!(expect_output(outcome), "/x/agent-wrapper/config.yaml");
}

#[test]
fn path_verb_with_undeterminable_location_is_an_error() {
    let outcome = resolve(argv(&["agent-wrapper", "path"]), no_env(), no_config);
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("config"),
        "message should mention the config location, got: {message}"
    );
}

fn expect_write(outcome: Outcome) -> (std::path::PathBuf, String, bool) {
    match outcome {
        Outcome::WriteFile {
            path,
            contents,
            force,
            ..
        } => (path, contents, force),
        other => panic!("expected Outcome::WriteFile, got {other:?}"),
    }
}

#[test]
fn init_on_fresh_path_writes_the_template_to_the_default_location() {
    let outcome = resolve(
        argv(&["agent-wrapper", "init"]),
        env_of(&[("HOME", "/h")]),
        no_config,
    );
    let (path, contents, force) = expect_write(outcome);
    assert_eq!(path, Path::new("/h/.config/agent-wrapper/config.yaml"));
    assert!(
        contents.contains("profiles:") && contents.contains("command:"),
        "contents should be the annotated template, got:\n{contents}"
    );
    assert!(
        !force,
        "a plain init must not authorize overwriting: the edge relies on this \
         to reject a config that appears after the existence check"
    );
}

#[test]
fn init_honors_config_flag() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--config", "/tmp/custom.yaml", "init"]),
        env_of(&[("HOME", "/h")]),
        no_config,
    );
    let (path, _, _) = expect_write(outcome);
    assert_eq!(path, Path::new("/tmp/custom.yaml"));
}

#[test]
fn init_aborts_when_config_already_exists() {
    let outcome = resolve(
        argv(&["agent-wrapper", "init"]),
        env_of(&[("HOME", "/h")]),
        |_: &Path| Ok("profiles:\n".to_string()),
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("/h/.config/agent-wrapper/config.yaml"),
        "message should name the existing config, got: {message}"
    );
    assert!(
        message.contains("`agent-wrapper init --force`"),
        "message should give the full copy-pasteable command, got: {message}"
    );
}

#[test]
fn init_hints_repeat_the_config_flag() {
    for (custom, quoted) in [
        (
            &["agent-wrapper", "--config", "/tmp/my config.yaml"][..],
            "'/tmp/my config.yaml'",
        ),
        (&["agent-wrapper", "--config=-team.yaml"][..], "-team.yaml"),
    ] {
        let existing = resolve(
            argv(&[custom, &["init"]].concat()),
            env_of(&[("HOME", "/h")]),
            config_text("profiles:\n"),
        );
        let (message, _) = expect_error(existing);
        assert!(
            message.contains(&format!("`agent-wrapper --config={quoted} init --force`")),
            "got: {message}"
        );

        let missing = resolve(
            argv(&[custom, &["list"]].concat()),
            env_of(&[("HOME", "/h")]),
            no_config,
        );
        let (message, _) = expect_error(missing);
        assert!(
            message.contains(&format!("`agent-wrapper --config={quoted} init`")),
            "got: {message}"
        );
    }
}

#[test]
fn init_hints_are_omitted_for_non_utf8_config_paths() {
    let bad = non_utf8();

    let existing = resolve(
        vec![
            OsString::from("agent-wrapper"),
            OsString::from("--config"),
            bad.clone(),
            OsString::from("init"),
        ],
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n"),
    );
    let (message, code) = expect_error(existing);
    assert_eq!(code, 2);
    assert!(message.contains("config already exists"), "got: {message}");
    assert!(
        !message.contains("agent-wrapper") && !message.contains("--force"),
        "must omit lossy overwrite hint, got: {message}"
    );

    let missing = resolve(
        vec![
            OsString::from("agent-wrapper"),
            OsString::from("--config"),
            bad,
            OsString::from("list"),
        ],
        env_of(&[("HOME", "/h")]),
        no_config,
    );
    let (message, code) = expect_error(missing);
    assert_eq!(code, 2);
    assert!(message.contains("no config found"), "got: {message}");
    assert!(
        !message.contains("agent-wrapper") && !message.contains("init"),
        "must omit lossy init hint, got: {message}"
    );
}

#[test]
fn init_force_overwrites_an_existing_config() {
    let outcome = resolve(
        argv(&["agent-wrapper", "init", "--force"]),
        env_of(&[("HOME", "/h")]),
        |_: &Path| Ok("profiles:\n".to_string()),
    );
    let (path, _, force) = expect_write(outcome);
    assert_eq!(path, Path::new("/h/.config/agent-wrapper/config.yaml"));
    assert!(force, "init --force must authorize overwriting at the edge");
}

#[test]
fn init_with_undeterminable_location_is_an_error() {
    let outcome = resolve(argv(&["agent-wrapper", "init"]), no_env(), no_config);
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("config"),
        "message should mention the config location, got: {message}"
    );
}

const FIXTURE: &str = r#"
profiles:
  claude:
    command: claude
    args: ["--continue", "arg two"]
    env:
      OVR: new
      ADDED: fresh
  bare:
    command: just-a-command
"#;

#[expect(
    clippy::unnecessary_wraps,
    reason = "must match the config-reader callback signature"
)]
fn fixture_config(_: &Path) -> Result<String, io::Error> {
    Ok(FIXTURE.to_string())
}

fn expect_launch(outcome: Outcome) -> LaunchPlan {
    match outcome {
        Outcome::Launch { plan, .. } => plan,
        other => panic!("expected Outcome::Launch, got {other:?}"),
    }
}

fn expect_warnings(outcome: Outcome) -> Vec<String> {
    match outcome {
        Outcome::Launch { warnings, .. } => warnings,
        other => panic!("expected Outcome::Launch, got {other:?}"),
    }
}

fn env_value<'p>(plan: &'p LaunchPlan, key: &str) -> Option<&'p str> {
    plan.env
        .get(OsStr::new(key))
        .map(|value| value.to_str().expect("utf-8 value"))
}

#[test]
fn profile_launch_overlays_env_on_inherited() {
    let outcome = resolve(
        argv(&["agent-wrapper", "claude"]),
        env_of(&[("HOME", "/h"), ("KEEP", "1"), ("OVR", "old")]),
        fixture_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(plan.command, "claude");
    assert_eq!(
        args_text(&plan),
        vec!["--continue".to_string(), "arg two".to_string()]
    );
    assert_eq!(env_value(&plan, "KEEP"), Some("1"), "inherited env kept");
    assert_eq!(
        env_value(&plan, "OVR"),
        Some("new"),
        "profile wins on conflict"
    );
    assert_eq!(
        env_value(&plan, "ADDED"),
        Some("fresh"),
        "profile adds new vars"
    );
}

#[test]
fn minimal_profile_defaults_args_and_env() {
    let outcome = resolve(
        argv(&["agent-wrapper", "bare"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(plan.command, "just-a-command");
    assert_eq!(args_text(&plan), Vec::<String>::new());
    assert_eq!(env_value(&plan, "HOME"), Some("/h"), "inherited env intact");
}

const CLEAN_FIXTURE: &str = r#"
profiles:
  cleaned:
    command: helper
    args: ["--go"]
    clean: true
    env:
      ONLY: mine
  dirty:
    command: helper
    env:
      ONLY: mine
"#;

#[expect(
    clippy::unnecessary_wraps,
    reason = "must match the config-reader callback signature"
)]
fn clean_fixture(_: &Path) -> Result<String, io::Error> {
    Ok(CLEAN_FIXTURE.to_string())
}

#[test]
fn no_clean_flag_overrides_a_clean_profile() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--no-clean", "cleaned"]),
        env_of(&[("HOME", "/h"), ("PATH", "/usr/bin")]),
        clean_fixture,
    );
    let plan = expect_launch(outcome);
    assert_eq!(plan.command, "helper");
    assert_eq!(env_value(&plan, "HOME"), Some("/h"), "parent env inherited");
    assert_eq!(
        env_value(&plan, "ONLY"),
        Some("mine"),
        "declared env overlaid"
    );
}

#[test]
fn clean_flag_overrides_a_non_clean_profile() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--clean", "dirty"]),
        env_of(&[("HOME", "/h")]),
        clean_fixture,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        env_value(&plan, "HOME"),
        None,
        "the flag wipes the parent env"
    );
    assert_eq!(env_value(&plan, "ONLY"), Some("mine"));
}

#[test]
fn clean_and_no_clean_together_is_a_usage_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--clean", "--no-clean", "dirty"]),
        env_of(&[("HOME", "/h")]),
        clean_fixture,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("--no-clean"),
        "supplying both flags should conflict, got: {message}"
    );
}

#[test]
fn show_of_a_clean_launch_is_one_env_command() {
    for (env, rendered) in [
        (
            env_of(&[("HOME", "/h"), ("PATH", "/bin")]),
            r#"command -p env -i PATH="$PATH" ONLY=mine helper --go"#,
        ),
        (
            env_of(&[("HOME", "/h")]),
            "command -p env -i ONLY=mine helper --go",
        ),
    ] {
        let outcome = resolve(
            argv(&["agent-wrapper", "show", "cleaned"]),
            env,
            clean_fixture,
        );
        assert_eq!(expect_output(outcome), rendered);
    }
}

#[test]
fn show_of_a_clean_launch_prints_the_profile_path() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "p"]),
        env_of(&[("HOME", "/h"), ("PATH", "/bin")]),
        config_text(
            "profiles:\n  p:\n    command: helper\n    clean: true\n    \
             env:\n      PATH: /opt/my agents\n",
        ),
    );
    assert_eq!(
        expect_output(outcome),
        "command -p env -i PATH='/opt/my agents' helper"
    );
}

#[test]
fn show_of_a_clean_launch_rejects_a_command_that_env_reads_as_a_variable() {
    let config = config_text("profiles:\n  p:\n    command: /opt/a=b/helper\n    clean: true\n");
    let env = || env_of(&[("HOME", "/h")]);

    let shown = resolve(argv(&["agent-wrapper", "show", "p"]), env(), &config);
    let (message, code) = expect_error(shown);
    assert_eq!(code, 2);
    assert!(message.contains("/opt/a=b/helper"), "{message}");

    let json = resolve(
        argv(&["agent-wrapper", "show", "--json", "p"]),
        env(),
        &config,
    );
    assert_eq!(expect_json(json)["command"], "/opt/a=b/helper");
    let launched = resolve(argv(&["agent-wrapper", "p"]), env(), &config);
    assert_eq!(expect_launch(launched).command, "/opt/a=b/helper");
}

#[test]
fn show_with_env_rejects_a_command_that_env_reads_as_a_variable() {
    let config =
        config_text("profiles:\n  p:\n    command: /opt/a=b/helper\n    env:\n      K: v\n");
    let env = || env_of(&[("HOME", "/h")]);

    let shown = resolve(argv(&["agent-wrapper", "show", "p"]), env(), &config);
    let (message, code) = expect_error(shown);
    assert_eq!(code, 2);
    assert!(
        message.contains("/opt/a=b/helper") && message.contains("show --json"),
        "{message}"
    );
}

#[test]
fn show_of_a_clean_launch_handles_a_leading_dash_command() {
    let bare_dash = config_text("profiles:\n  p:\n    command: -helper\n    clean: true\n");
    assert_eq!(
        expect_output(resolve(
            argv(&["agent-wrapper", "show", "p"]),
            env_of(&[("HOME", "/h")]),
            &bare_dash,
        )),
        "command -p env -i -- -helper"
    );
    assert_eq!(
        expect_output(resolve(
            argv(&["agent-wrapper", "show", "p"]),
            env_of(&[("HOME", "/h"), ("PATH", "/bin")]),
            bare_dash,
        )),
        r#"command -p env -i PATH="$PATH" -helper"#
    );

    let with_env = config_text(
        "profiles:\n  p:\n    command: -helper\n    clean: true\n    env:\n      K: v\n",
    );
    assert_eq!(
        expect_output(resolve(
            argv(&["agent-wrapper", "show", "p"]),
            env_of(&[("HOME", "/h")]),
            with_env,
        )),
        "command -p env -i K=v -helper"
    );

    let single_dash = config_text("profiles:\n  p:\n    command: '-'\n    clean: true\n");
    let (message, code) = expect_error(resolve(
        argv(&["agent-wrapper", "show", "p"]),
        env_of(&[("HOME", "/h")]),
        single_dash,
    ));
    assert_eq!(code, 2);
    assert!(message.contains("show --json"), "{message}");
}

#[test]
fn show_with_no_clean_flag_omits_env_i() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--no-clean", "show", "cleaned"]),
        env_of(&[("HOME", "/h"), ("PATH", "/usr/bin")]),
        clean_fixture,
    );
    let text = expect_output(outcome);
    assert_eq!(text, "command -p env ONLY=mine helper --go");
}

#[test]
fn unknown_profile_lists_available_profiles() {
    let outcome = resolve(
        argv(&["agent-wrapper", "nope"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("nope"),
        "message should name the unknown profile, got: {message}"
    );
    let bare = message.find("bare").expect("lists 'bare'");
    let claude = message.find("claude").expect("lists 'claude'");
    assert!(bare < claude, "profiles listed sorted, got: {message}");
}

#[test]
fn invalid_yaml_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--config", "/c.yaml", "claude"]),
        env_of(&[("HOME", "/h")]),
        |_: &Path| Ok("profiles: [not, a, map".to_string()),
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("config"),
        "message should mention the config, got: {message}"
    );
}

fn config_text(text: &'static str) -> impl Fn(&Path) -> Result<String, io::Error> {
    move |_: &Path| Ok(text.to_string())
}

#[test]
fn duplicate_profile_name_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--config", "/c.yaml", "dup"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n  dup:\n    command: x\n  dup:\n    command: y\n"),
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("duplicate"),
        "message should flag the duplicate, got: {message}"
    );
}

#[test]
fn invalid_profile_name_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n  \"bad name\":\n    command: x\n"),
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("bad name"),
        "message should name the invalid profile, got: {message}"
    );
}

#[test]
fn non_scalar_env_value_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "a"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n  a:\n    command: x\n    env:\n      L: [1, 2]\n"),
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("config"),
        "message should mention the config, got: {message}"
    );
}

#[test]
fn unknown_config_key_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n  a:\n    command: x\n    arg: [\"-x\"]\n"),
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("config"),
        "message should mention the config, got: {message}"
    );
}

#[test]
fn bare_invocation_prints_usage_and_profiles() {
    let outcome = resolve(
        argv(&["agent-wrapper"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let text = expect_output(outcome);
    assert!(text.contains("Usage"), "should include usage, got: {text}");
    assert!(
        text.contains("bare") && text.contains("claude"),
        "should list profiles, got: {text}"
    );
}

#[test]
fn bare_invocation_with_invalid_config_is_an_error() {
    let outcome = resolve(
        argv(&["agent-wrapper"]),
        env_of(&[("HOME", "/h")]),
        |_: &Path| Ok("profiles: [not, a, map".to_string()),
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("config"),
        "message should mention the config, got: {message}"
    );
}

#[test]
fn bare_invocation_with_unreadable_config_is_an_error() {
    let outcome = resolve(
        argv(&["agent-wrapper"]),
        env_of(&[("HOME", "/h")]),
        |_: &Path| Err(io::ErrorKind::PermissionDenied.into()),
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("read"),
        "message should describe the read failure, got: {message}"
    );
}

#[test]
fn bare_invocation_without_config_errors_pointing_at_init() {
    let outcome = resolve(
        argv(&["agent-wrapper"]),
        env_of(&[("HOME", "/h")]),
        no_config,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("init"),
        "should hint at init, got: {message}"
    );
}

#[test]
fn bare_invocation_with_undeterminable_config_location_is_an_error() {
    let outcome = resolve(argv(&["agent-wrapper"]), no_env(), no_config);
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("config"),
        "message should mention the config location, got: {message}"
    );
}

const SHADOW_FIXTURE: &str = r"
profiles:
  path:
    command: path-agent
    env:
      FROM_PROFILE: yes
  claude:
    command: claude
";

#[expect(
    clippy::unnecessary_wraps,
    reason = "must match the config-reader callback signature"
)]
fn shadow_config(_: &Path) -> Result<String, io::Error> {
    Ok(SHADOW_FIXTURE.to_string())
}

#[test]
fn bare_reserved_verb_wins_over_shadowing_profile() {
    let outcome = resolve(
        argv(&["agent-wrapper", "path"]),
        env_of(&[("HOME", "/h")]),
        shadow_config,
    );
    let text = expect_output(outcome);
    assert_eq!(text, "/h/.config/agent-wrapper/config.yaml");
}

#[test]
fn run_reaches_a_profile_named_like_a_reserved_verb() {
    let outcome = resolve(
        argv(&["agent-wrapper", "run", "path"]),
        env_of(&[("HOME", "/h")]),
        shadow_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(plan.command, "path-agent");
    assert_eq!(env_value(&plan, "FROM_PROFILE"), Some("yes"));
}

#[test]
fn run_launches_an_ordinary_profile_too() {
    let outcome = resolve(
        argv(&["agent-wrapper", "run", "claude"]),
        env_of(&[("HOME", "/h"), ("KEEP", "1")]),
        fixture_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(plan.command, "claude");
    assert_eq!(
        args_text(&plan),
        vec!["--continue".to_string(), "arg two".to_string()]
    );
    assert_eq!(env_value(&plan, "KEEP"), Some("1"), "inherited env kept");
}

#[test]
fn run_with_unknown_profile_lists_available() {
    let outcome = resolve(
        argv(&["agent-wrapper", "run", "nope"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("nope"),
        "message should name the unknown profile, got: {message}"
    );
}

#[test]
fn run_forwards_pass_through_args() {
    // clap consumes the `--` separator on the `run` path.
    for invocation in [
        &["agent-wrapper", "run", "claude", "--", "--extra"][..],
        &["agent-wrapper", "run", "claude", "--extra"][..],
    ] {
        let outcome = resolve(argv(invocation), env_of(&[("HOME", "/h")]), fixture_config);
        let plan = expect_launch(outcome);
        assert_eq!(
            args_text(&plan),
            vec![
                "--continue".to_string(),
                "arg two".to_string(),
                "--extra".to_string(),
            ],
            "{invocation:?} should append the pass-through arg after configured args"
        );
    }
}

#[test]
fn launching_a_shadowing_profile_warns() {
    let outcome = resolve(
        argv(&["agent-wrapper", "run", "path"]),
        env_of(&[("HOME", "/h")]),
        shadow_config,
    );
    let warnings = expect_warnings(outcome);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("path") && w.contains("shadows")),
        "should warn that 'path' shadows a reserved verb, got: {warnings:?}"
    );
}

#[test]
fn shadow_warning_fires_regardless_of_which_profile_launches() {
    let outcome = resolve(
        argv(&["agent-wrapper", "claude"]),
        env_of(&[("HOME", "/h")]),
        shadow_config,
    );
    let warnings = expect_warnings(outcome);
    assert!(
        warnings.iter().any(|w| w.contains("path")),
        "should warn about the shadowing 'path' profile, got: {warnings:?}"
    );
}

#[test]
fn a_clean_config_produces_no_shadow_warnings() {
    let outcome = resolve(
        argv(&["agent-wrapper", "claude"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let warnings = expect_warnings(outcome);
    assert!(
        warnings.is_empty(),
        "no shadowing profile, no warnings, got: {warnings:?}"
    );
}

const LIST_FIXTURE: &str = r"
profiles:
  zeta:
    command: codex
    agent_type: codex
  alpha:
    command: claude
    agent_type: claude
  bare:
    command: just-a-command
";

#[expect(
    clippy::unnecessary_wraps,
    reason = "must match the config-reader callback signature"
)]
fn list_config(_: &Path) -> Result<String, io::Error> {
    Ok(LIST_FIXTURE.to_string())
}

#[test]
fn list_prints_rows_sorted_by_name() {
    for verb in ["list", "ls"] {
        let outcome = resolve(
            argv(&["agent-wrapper", verb]),
            env_of(&[("HOME", "/h")]),
            list_config,
        );
        let text = expect_output(outcome);
        let names: Vec<&str> = text
            .lines()
            .skip(1)
            .map(|line| line.split_whitespace().next().unwrap())
            .collect();
        assert_eq!(
            names,
            vec!["alpha", "bare", "zeta"],
            "{verb} should list every profile sorted by name, got:\n{text}"
        );
    }
}

#[test]
fn list_columns_are_name_type_command_extends() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    let text = expect_output(outcome);
    let alpha = text.lines().find(|l| l.starts_with("alpha")).unwrap();
    assert_eq!(
        alpha.split_whitespace().collect::<Vec<_>>(),
        vec!["alpha", "claude", "claude", "none"],
        "columns should be name, agent_type, command, extends, got: {alpha}"
    );
    let bare = text.lines().find(|l| l.starts_with("bare")).unwrap();
    assert_eq!(
        bare.split_whitespace().collect::<Vec<_>>(),
        vec!["bare", "none", "just-a-command", "none"],
        "an unset agent_type and no parent should both render as `none`, got: {bare}"
    );
}

#[test]
fn list_first_line_names_the_four_columns() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    let text = expect_output(outcome);
    let header = text.lines().next().unwrap();
    assert_eq!(
        header.split_whitespace().collect::<Vec<_>>(),
        vec!["name", "agent_type", "command", "extends"],
        "the first line should name the columns in lowercase, got: {header}"
    );
}

#[test]
fn list_output_is_plain_no_box_drawing() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    let text = expect_output(outcome);
    assert!(
        text.is_ascii() && !text.chars().any(|c| c == '│' || c == '─' || c == '┼'),
        "output must be plain and greppable, got:\n{text}"
    );
}

#[test]
fn list_type_filters_rows() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list", "--type", "codex"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    let text = expect_output(outcome);
    let names: Vec<&str> = text
        .lines()
        .skip(1)
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["zeta"],
        "--type codex should keep only codex profiles, got:\n{text}"
    );
}

#[test]
fn list_type_none_matches_profiles_without_agent_type() {
    let outcome = resolve(
        argv(&["agent-wrapper", "ls", "--type", "none"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    let text = expect_output(outcome);
    let names: Vec<&str> = text
        .lines()
        .skip(1)
        .map(|line| line.split_whitespace().next().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["bare"],
        "--type none should match profiles with no agent_type, got:\n{text}"
    );
}

#[test]
fn list_type_with_no_matches_prints_the_header_alone() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list", "--type", "nonexistent"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    assert_eq!(
        expect_output(outcome),
        "name  agent_type  command  extends",
        "an unmatched filter should leave the header padded to its own words"
    );
}

#[test]
fn list_type_without_a_value_is_a_usage_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list", "--type"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("--type"),
        "message should name the flag missing its value, got: {message}"
    );
}

#[test]
fn list_on_empty_config_prints_the_header_alone() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n"),
    );
    assert_eq!(
        expect_output(outcome),
        "name  agent_type  command  extends",
        "an empty config should list no profiles under the header"
    );
}

#[test]
fn list_with_missing_config_errors_pointing_at_init() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list"]),
        env_of(&[("HOME", "/h")]),
        no_config,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("init"),
        "a missing config should point at init, got: {message}"
    );
}

#[test]
fn list_profile_named_like_a_reserved_verb_is_shadowed() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n  list:\n    command: list-agent\n"),
    );
    let text = expect_output(outcome);
    let row = text.lines().nth(1).unwrap_or_default();
    let cells: Vec<&str> = row.split_whitespace().collect();
    assert!(
        cells.first() == Some(&"list") && cells.contains(&"list-agent"),
        "the built-in list should run and print the profile row, got:\n{text}"
    );
}

#[test]
fn no_home_at_all_is_an_error() {
    let (_, outcome) = requested_config_path(&["agent-wrapper", "myprofile"], no_env());
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("config"),
        "message should mention config location, got: {message}"
    );
}

const SHOW_FIXTURE: &str = r#"
profiles:
  full:
    command: claude
    args: ["--model", "sonnet", "arg two"]
    env:
      TOKEN: "a b$c"
      EDITOR: nvim
  bare:
    command: just-a-command
"#;

#[expect(
    clippy::unnecessary_wraps,
    reason = "must match the config-reader callback signature"
)]
fn show_config(_: &Path) -> Result<String, io::Error> {
    Ok(SHOW_FIXTURE.to_string())
}

#[test]
fn show_renders_env_and_command_as_one_env_command() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "full"]),
        env_of(&[("HOME", "/h")]),
        show_config,
    );
    let text = expect_output(outcome);
    assert_eq!(
        text, "command -p env EDITOR=nvim TOKEN='a b$c' claude --model sonnet 'arg two'",
        "unexpected show rendering:\n{text}"
    );
}

#[test]
fn show_of_a_minimal_profile_is_just_the_command() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "bare"]),
        env_of(&[("HOME", "/h")]),
        show_config,
    );
    let text = expect_output(outcome);
    assert_eq!(
        text, "just-a-command",
        "a profile with no args or env should render only its command, got:\n{text}"
    );
}

#[test]
fn show_rejects_a_variable_name_that_is_not_portable() {
    for name in ["my-key", "1ST", "A; tool B", "-x", ""] {
        let config =
            format!("profiles:\n  p:\n    command: tool\n    env:\n      {name:?}: hunter2\n");
        let run = |words: &[&str]| {
            resolve(argv(words), env_of(&[("HOME", "/h")]), |_: &Path| {
                Ok(config.clone())
            })
        };

        for mode in ["--clean", "--no-clean"] {
            let (message, code) = expect_error(run(&["agent-wrapper", mode, "show", "p"]));
            assert_eq!(code, 2);
            assert!(message.contains(&format!("'{name}'")), "{message}");
            assert!(!message.contains("hunter2"), "{message}");
        }

        let shown = expect_json(run(&["agent-wrapper", "show", "--json", "p"]));
        assert_eq!(shown["env"], json!({name: "hunter2"}));
        let plan = expect_launch(run(&["agent-wrapper", "p"]));
        assert_eq!(env_value(&plan, name), Some("hunter2"));
    }
}

#[test]
fn show_does_not_leak_inherited_environment() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "bare"]),
        env_of(&[("HOME", "/h"), ("SECRET", "hunter2")]),
        show_config,
    );
    let text = expect_output(outcome);
    assert!(
        !text.contains("SECRET") && !text.contains("hunter2"),
        "inherited env must not appear in show output, got:\n{text}"
    );
}

#[test]
fn show_of_unknown_profile_lists_available() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "nope"]),
        env_of(&[("HOME", "/h")]),
        show_config,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("nope") && message.contains("bare") && message.contains("full"),
        "should name the unknown profile and list available ones, got: {message}"
    );
}

#[test]
fn show_without_a_profile_is_a_usage_error() {
    let outcome = resolve(argv(&["agent-wrapper", "show"]), no_env(), no_config);
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("Usage") || message.contains("<PROFILE>"),
        "message should show usage for the missing profile, got: {message}"
    );
}

#[test]
fn show_reaches_a_profile_named_like_a_reserved_verb() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "path"]),
        env_of(&[("HOME", "/h")]),
        shadow_config,
    );
    let text = expect_output(outcome);
    assert_eq!(text, "command -p env FROM_PROFILE=yes path-agent");
}

#[test]
fn show_with_missing_config_errors_pointing_at_init() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "anything"]),
        env_of(&[("HOME", "/h")]),
        no_config,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("init"),
        "a missing config should point at init, got: {message}"
    );
}

#[test]
fn bare_pass_through_appends_after_configured_args_both_spellings() {
    for invocation in [
        &["agent-wrapper", "claude", "--model", "haiku"][..],
        &["agent-wrapper", "claude", "--", "--model", "haiku"][..],
    ] {
        let outcome = resolve(argv(invocation), env_of(&[("HOME", "/h")]), fixture_config);
        let plan = expect_launch(outcome);
        assert_eq!(
            args_text(&plan),
            vec![
                "--continue".to_string(),
                "arg two".to_string(),
                "--model".to_string(),
                "haiku".to_string(),
            ],
            "{invocation:?} should forward `--model haiku` after the configured args"
        );
    }
}

#[test]
fn pass_through_preserves_arguments_with_spaces() {
    let outcome = resolve(
        argv(&["agent-wrapper", "claude", "one arg", "two words"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        args_text(&plan),
        vec![
            "--continue".to_string(),
            "arg two".to_string(),
            "one arg".to_string(),
            "two words".to_string(),
        ],
    );
}

#[test]
fn pass_through_forwards_wrapper_like_flags_to_the_child() {
    let outcome = resolve(
        argv(&["agent-wrapper", "claude", "--clean"]),
        env_of(&[("HOME", "/h"), ("KEEP", "1")]),
        fixture_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        args_text(&plan),
        vec![
            "--continue".to_string(),
            "arg two".to_string(),
            "--clean".to_string(),
        ],
        "`--clean` after the profile name is forwarded to the child"
    );
    assert_eq!(
        env_value(&plan, "KEEP"),
        Some("1"),
        "the forwarded `--clean` must not put the wrapper into clean mode"
    );
}

#[test]
fn wrapper_flag_before_profile_applies_while_trailing_args_pass_through() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--clean", "dirty", "--model", "haiku"]),
        env_of(&[("HOME", "/h")]),
        clean_fixture,
    );
    let plan = expect_launch(outcome);
    assert_eq!(env_value(&plan, "HOME"), None, "wrapper `--clean` applied");
    assert_eq!(
        args_text(&plan),
        vec!["--model".to_string(), "haiku".to_string()],
        "trailing args forwarded to the agent"
    );
}

#[test]
fn bare_form_forwards_a_literal_double_dash_after_the_separator() {
    let outcome = resolve(
        argv(&["agent-wrapper", "claude", "--", "--", "tail"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        args_text(&plan),
        vec![
            "--continue".to_string(),
            "arg two".to_string(),
            "--".to_string(),
            "tail".to_string(),
        ],
    );
}

#[test]
fn pass_through_on_a_profile_with_no_configured_args() {
    let outcome = resolve(
        argv(&["agent-wrapper", "bare", "--only", "these"]),
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        args_text(&plan),
        vec!["--only".to_string(), "these".to_string()],
        "with no configured args, pass-through args stand alone"
    );
}

#[test]
fn show_reflects_pass_through_args_both_spellings() {
    for invocation in [
        &["agent-wrapper", "show", "full", "--model", "haiku"][..],
        &["agent-wrapper", "show", "full", "--", "--model", "haiku"][..],
    ] {
        let outcome = resolve(argv(invocation), env_of(&[("HOME", "/h")]), show_config);
        let text = expect_output(outcome);
        assert_eq!(
            text,
            "command -p env EDITOR=nvim TOKEN='a b$c' claude --model sonnet 'arg two' --model haiku",
            "{invocation:?} show should append the pass-through args, quoted, got:\n{text}"
        );
    }
}

#[test]
fn show_quotes_pass_through_args_with_spaces() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "bare", "a b"]),
        env_of(&[("HOME", "/h")]),
        show_config,
    );
    let text = expect_output(outcome);
    assert_eq!(
        text, "just-a-command 'a b'",
        "a pass-through arg with a space is shell-quoted, got:\n{text}"
    );
}

const EXTENDS_FIXTURE: &str = r#"
profiles:
  base:
    command: acme-agent
    args: ["--mode", "fast", "--yes"]
    env:
      ACME_ENDPOINT: http://localhost:9000
      ACME_MODEL: small
    agent_type: acme
  careful:
    extends: base
    args: ["--mode", "careful"]
    env:
      ACME_MODEL: large
  alias:
    extends: base
  sealed:
    command: acme-sealed
    clean: true
    env:
      ACME_MODEL: small
  sealed-child:
    extends: sealed
"#;

#[expect(
    clippy::unnecessary_wraps,
    reason = "must match the config-reader callback signature"
)]
fn extends_config(_: &Path) -> Result<String, io::Error> {
    Ok(EXTENDS_FIXTURE.to_string())
}

#[test]
fn launching_a_child_uses_the_resolved_command_args_and_env() {
    let outcome = resolve(
        argv(&["agent-wrapper", "careful"]),
        env_of(&[("HOME", "/h")]),
        extends_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        (plan.command.to_str().unwrap(), args_text(&plan)),
        (
            "acme-agent",
            vec!["--mode".to_string(), "careful".to_string()]
        )
    );
    assert_eq!(
        env_value(&plan, "ACME_ENDPOINT"),
        Some("http://localhost:9000"),
        "the parent env reaches the launch"
    );
    assert_eq!(
        env_value(&plan, "ACME_MODEL"),
        Some("large"),
        "the child env wins"
    );
    assert_eq!(env_value(&plan, "HOME"), Some("/h"), "inherited env kept");
}

#[test]
fn show_of_a_child_renders_the_resolved_env_and_command() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "careful"]),
        env_of(&[("HOME", "/h")]),
        extends_config,
    );
    let text = expect_output(outcome);
    assert_eq!(
        text,
        "command -p env ACME_ENDPOINT=http://localhost:9000 ACME_MODEL=large \
         acme-agent --mode careful",
        "show should render the resolved profile, got:\n{text}"
    );
}

#[test]
fn pass_through_args_follow_the_inherited_args() {
    let outcome = resolve(
        argv(&["agent-wrapper", "alias", "--session", "s1"]),
        env_of(&[("HOME", "/h")]),
        extends_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        args_text(&plan),
        vec![
            "--mode".to_string(),
            "fast".to_string(),
            "--yes".to_string(),
            "--session".to_string(),
            "s1".to_string(),
        ]
    );
}

#[test]
fn show_of_an_alias_puts_inherited_args_before_the_pass_through() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "alias", "--session", "s1"]),
        env_of(&[("HOME", "/h")]),
        extends_config,
    );
    let text = expect_output(outcome);
    assert_eq!(
        text,
        "command -p env ACME_ENDPOINT=http://localhost:9000 ACME_MODEL=small \
         acme-agent --mode fast --yes --session s1",
        "got:\n{text}"
    );
}

#[test]
fn show_of_a_clean_child_is_an_env_command() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "sealed-child"]),
        env_of(&[("HOME", "/h")]),
        extends_config,
    );
    assert_eq!(
        expect_output(outcome),
        "command -p env -i ACME_MODEL=small acme-sealed"
    );
}

#[test]
fn a_child_of_a_clean_parent_launches_clean() {
    let outcome = resolve(
        argv(&["agent-wrapper", "sealed-child"]),
        env_of(&[("HOME", "/h"), ("SECRET", "s")]),
        extends_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(
        env_text(&plan),
        vec![("ACME_MODEL".to_string(), "small".to_string())],
        "an inherited clean profile launches with only its declared env"
    );
}

#[test]
fn no_clean_flag_overrides_an_inherited_clean_profile() {
    let outcome = resolve(
        argv(&["agent-wrapper", "--no-clean", "sealed-child"]),
        env_of(&[("HOME", "/h"), ("PATH", "/usr/bin")]),
        extends_config,
    );
    let plan = expect_launch(outcome);
    assert_eq!(env_value(&plan, "HOME"), Some("/h"), "parent env inherited");
}

#[test]
fn list_type_matches_a_child_that_inherits_its_agent_type() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list", "--type", "acme"]),
        env_of(&[("HOME", "/h")]),
        extends_config,
    );
    let text = expect_output(outcome);
    assert_eq!(
        text,
        "name     agent_type  command     extends\n\
         alias    acme        acme-agent  base\n\
         base     acme        acme-agent  none\n\
         careful  acme        acme-agent  base",
        "children should match their inherited type and show the resolved command, got:\n{text}"
    );
}

#[test]
fn extending_an_unknown_profile_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "careful"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n  careful:\n    extends: missing\n"),
    );
    assert_eq!(
        expect_error(outcome),
        (
            "invalid config: profile 'careful' extends unknown profile 'missing'".to_string(),
            2
        )
    );
}

#[test]
fn a_self_extending_profile_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "careful"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n  careful:\n    extends: careful\n"),
    );
    assert_eq!(
        expect_error(outcome),
        (
            "invalid config: profile 'careful' extends itself".to_string(),
            2
        )
    );
}

#[test]
fn a_chain_of_extends_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list"]),
        env_of(&[("HOME", "/h")]),
        config_text(
            "profiles:\n  root:\n    command: x\n  base:\n    extends: root\n  \
             careful:\n    extends: base\n",
        ),
    );
    assert_eq!(
        expect_error(outcome),
        (
            "invalid config: profile 'careful' extends 'base', \
             which itself extends 'root'. One level only, a parent may not have extends."
                .to_string(),
            2
        )
    );
}

#[test]
fn a_profile_with_neither_command_nor_extends_is_a_config_error() {
    let outcome = resolve(
        argv(&["agent-wrapper", "base"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n  base:\n    args: [\"--mode\"]\n"),
    );
    assert_eq!(
        expect_error(outcome),
        (
            "invalid config: profile 'base' is missing a command and does not extend a profile"
                .to_string(),
            2
        )
    );
}

fn non_utf8() -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(vec![0xff, 0xfe])
}

#[test]
fn non_utf8_inherited_env_reaches_the_plan_byte_for_byte() {
    let bad = non_utf8();
    let mut env = env_of(&[("HOME", "/h")]);
    env.push((OsString::from("BADVAR"), bad.clone()));
    let outcome = resolve(argv(&["agent-wrapper", "claude"]), env, fixture_config);
    let plan = expect_launch(outcome);
    assert_eq!(
        plan.env.get(OsStr::new("BADVAR")),
        Some(&bad),
        "value must not be lossily converted"
    );
}

#[test]
fn non_utf8_pass_through_arg_reaches_the_plan_byte_for_byte() {
    let bad = non_utf8();
    for mut invocation in [
        argv(&["agent-wrapper", "claude"]),
        argv(&["agent-wrapper", "run", "claude"]),
    ] {
        invocation.push(bad.clone());
        let outcome = resolve(invocation, env_of(&[("HOME", "/h")]), fixture_config);
        let plan = expect_launch(outcome);
        assert_eq!(
            plan.args.last(),
            Some(&bad),
            "pass-through arg must not be lossily converted"
        );
    }
}

#[test]
fn non_utf8_config_flag_reaches_the_reader_byte_for_byte() {
    use std::os::unix::ffi::OsStrExt;

    let bad = non_utf8();
    let mut requested = None;
    let outcome = resolve(
        vec![
            OsString::from("agent-wrapper"),
            OsString::from("--config"),
            bad.clone(),
            OsString::from("claude"),
        ],
        no_env(),
        |p: &Path| {
            requested = Some(p.to_path_buf());
            Err(io::ErrorKind::NotFound.into())
        },
    );
    let (_, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert_eq!(
        requested.as_deref().map(|p| p.as_os_str().as_bytes()),
        Some(bad.as_bytes())
    );
}

#[test]
fn non_utf8_profile_name_is_a_usage_error() {
    let outcome = resolve(
        vec![OsString::from("agent-wrapper"), non_utf8()],
        env_of(&[("HOME", "/h")]),
        fixture_config,
    );
    let (message, code) = expect_error(outcome);
    assert_eq!(code, 2);
    assert!(
        message.contains("UTF-8"),
        "should name the encoding problem, got: {message}"
    );
}

#[test]
fn show_renders_a_non_utf8_pass_through_arg_lossily() {
    let mut invocation = argv(&["agent-wrapper", "show", "claude"]);
    invocation.push(non_utf8());
    let outcome = resolve(invocation, env_of(&[("HOME", "/h")]), fixture_config);
    let text = expect_output(outcome);
    assert!(
        text.contains('\u{FFFD}'),
        "show is display-only, so it substitutes the replacement character, got: {text}"
    );
}

const APPEND_ARGS_FIXTURE: &str = r#"
profiles:
  base:
    command: acme-agent
    args: ["-c", "provider=acme", "-c", "endpoint=acme.invalid"]
  child:
    extends: base
    append_args: ["-c", "model=big", "-c", "effort=high"]
"#;

#[test]
fn show_renders_append_args_after_parent_args_before_pass_through() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "child", "--", "a prompt"]),
        env_of(&[("HOME", "/h")]),
        config_text(APPEND_ARGS_FIXTURE),
    );
    assert_eq!(
        expect_output(outcome),
        "acme-agent -c 'provider=acme' -c 'endpoint=acme.invalid' -c 'model=big' -c 'effort=high' 'a prompt'"
    );
}

#[test]
fn launch_places_append_args_between_parent_args_and_pass_through() {
    let outcome = resolve(
        argv(&["agent-wrapper", "child", "--", "a prompt"]),
        env_of(&[("HOME", "/h")]),
        config_text(APPEND_ARGS_FIXTURE),
    );
    let plan = expect_launch(outcome);
    assert_eq!(plan.command, "acme-agent");
    assert_eq!(
        args_text(&plan),
        [
            "-c",
            "provider=acme",
            "-c",
            "endpoint=acme.invalid",
            "-c",
            "model=big",
            "-c",
            "effort=high",
            "a prompt"
        ]
    );
}

#[test]
fn invalid_append_args_reports_exact_config_errors_and_exit_two() {
    for (text, message) in [
        (
            "profiles:\n  base:\n    command: acme-agent\n  child:\n    extends: base\n    args: []\n    append_args: []\n",
            "invalid config: profile 'child' declares both args and append_args",
        ),
        (
            "profiles:\n  child:\n    command: acme-agent\n    append_args: []\n",
            "invalid config: profile 'child' declares append_args but does not extend a profile",
        ),
    ] {
        let outcome = resolve(
            argv(&["agent-wrapper", "show", "child"]),
            env_of(&[("HOME", "/h")]),
            config_text(text),
        );
        assert_eq!(expect_error(outcome), (message.to_string(), 2));
    }
}

fn expect_json(outcome: Outcome) -> Value {
    let text = expect_output(outcome);
    serde_json::from_str(&text).unwrap_or_else(|err| panic!("output is not JSON ({err}):\n{text}"))
}

#[test]
fn list_json_prints_one_object_per_profile_sorted_by_name() {
    for verb in ["list", "ls"] {
        let outcome = resolve(
            argv(&["agent-wrapper", verb, "--json"]),
            env_of(&[("HOME", "/h")]),
            list_config,
        );
        assert_eq!(
            expect_json(outcome),
            json!([
                {"name": "alpha", "agent_type": "claude", "command": "claude", "extends": null},
                {"name": "bare", "agent_type": null, "command": "just-a-command", "extends": null},
                {"name": "zeta", "agent_type": "codex", "command": "codex", "extends": null},
            ]),
            "{verb} --json"
        );
    }
}

#[test]
fn list_json_honors_type_and_names_the_parent() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list", "--type", "acme", "--json"]),
        env_of(&[("HOME", "/h")]),
        extends_config,
    );
    assert_eq!(
        expect_json(outcome),
        json!([
            {"name": "alias", "agent_type": "acme", "command": "acme-agent", "extends": "base"},
            {"name": "base", "agent_type": "acme", "command": "acme-agent", "extends": null},
            {"name": "careful", "agent_type": "acme", "command": "acme-agent", "extends": "base"},
        ])
    );
}

#[test]
fn list_json_type_none_matches_profiles_without_agent_type() {
    let outcome = resolve(
        argv(&["agent-wrapper", "ls", "--json", "--type", "none"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    assert_eq!(
        expect_json(outcome),
        json!([{"name": "bare", "agent_type": null, "command": "just-a-command", "extends": null}])
    );
}

#[test]
fn list_json_keeps_unset_values_apart_from_the_word_none() {
    let outcome = resolve(
        argv(&["agent-wrapper", "list", "--json"]),
        env_of(&[("HOME", "/h")]),
        config_text(
            "profiles:\n  none:\n    command: acme-agent\n    agent_type: none\n  \
             orphan:\n    command: acme-agent\n  \
             child:\n    extends: none\n    agent_type: acme\n",
        ),
    );
    assert_eq!(
        expect_json(outcome),
        json!([
            {"name": "child", "agent_type": "acme", "command": "acme-agent", "extends": "none"},
            {"name": "none", "agent_type": "none", "command": "acme-agent", "extends": null},
            {"name": "orphan", "agent_type": null, "command": "acme-agent", "extends": null},
        ])
    );
}

#[test]
fn list_json_without_rows_is_an_empty_array() {
    let unmatched = resolve(
        argv(&["agent-wrapper", "list", "--json", "--type", "nonexistent"]),
        env_of(&[("HOME", "/h")]),
        list_config,
    );
    assert_eq!(expect_json(unmatched), json!([]));

    let empty = resolve(
        argv(&["agent-wrapper", "list", "--json"]),
        env_of(&[("HOME", "/h")]),
        config_text("profiles:\n"),
    );
    assert_eq!(expect_json(empty), json!([]));
}

#[test]
fn show_json_prints_env_command_args_and_parent() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "full", "--json"]),
        env_of(&[("HOME", "/h"), ("SECRET", "hunter2")]),
        show_config,
    );
    assert_eq!(
        expect_json(outcome),
        json!({
            "env": {"EDITOR": "nvim", "TOKEN": "a b$c"},
            "command": "claude",
            "args": ["--model", "sonnet", "arg two"],
            "clean": false,
            "extends": null,
        })
    );
}

#[test]
fn show_json_of_a_minimal_profile_has_empty_env_and_args() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "--json", "bare"]),
        env_of(&[("HOME", "/h")]),
        show_config,
    );
    assert_eq!(
        expect_json(outcome),
        json!({"env": {}, "command": "just-a-command", "args": [], "clean": false, "extends": null})
    );
}

#[test]
fn show_json_appends_pass_through_args_after_the_configured_args() {
    let outcome = resolve(
        argv(&[
            "agent-wrapper",
            "show",
            "--json",
            "full",
            "--model",
            "haiku",
        ]),
        env_of(&[("HOME", "/h")]),
        show_config,
    );
    assert_eq!(
        expect_json(outcome)["args"],
        json!(["--model", "sonnet", "arg two", "--model", "haiku"])
    );
}

#[test]
fn show_json_flag_goes_before_or_directly_after_the_profile_name() {
    let before = expect_output(resolve(
        argv(&["agent-wrapper", "show", "--json", "full", "x"]),
        env_of(&[("HOME", "/h")]),
        show_config,
    ));
    for invocation in [
        &["agent-wrapper", "show", "full", "--json", "x"][..],
        &["agent-wrapper", "show", "full", "--json", "--", "x"][..],
    ] {
        let outcome = resolve(argv(invocation), env_of(&[("HOME", "/h")]), show_config);
        assert_eq!(expect_output(outcome), before, "{invocation:?}");
    }
}

#[test]
fn show_forwards_json_after_the_first_pass_through_arg_or_separator() {
    for (invocation, rendered) in [
        (
            &["agent-wrapper", "show", "bare", "--", "--json"][..],
            "just-a-command --json",
        ),
        (
            &["agent-wrapper", "show", "bare", "x", "--json"][..],
            "just-a-command x --json",
        ),
    ] {
        let outcome = resolve(argv(invocation), env_of(&[("HOME", "/h")]), show_config);
        assert_eq!(expect_output(outcome), rendered, "{invocation:?}");
    }
}

#[test]
fn show_json_of_a_clean_child_has_its_own_env_command_and_parent() {
    let outcome = resolve(
        argv(&["agent-wrapper", "show", "--json", "sealed-child"]),
        env_of(&[("HOME", "/h"), ("PATH", "/bin")]),
        extends_config,
    );
    assert_eq!(
        expect_json(outcome),
        json!({
            "env": {"ACME_MODEL": "small"},
            "command": "acme-sealed",
            "args": [],
            "clean": true,
            "extends": "sealed",
        })
    );
}

#[test]
fn show_json_reports_effective_clean_after_overrides_without_inherited_env() {
    let caller_env = || env_of(&[("HOME", "/h"), ("PATH", "/bin"), ("SECRET", "hunter2")]);

    for (invocation, expected_clean) in [
        (&["agent-wrapper", "show", "--json", "cleaned"][..], true),
        (
            &["agent-wrapper", "--no-clean", "show", "--json", "cleaned"][..],
            false,
        ),
        (&["agent-wrapper", "show", "--json", "dirty"][..], false),
        (
            &["agent-wrapper", "--clean", "show", "--json", "dirty"][..],
            true,
        ),
    ] {
        let json = expect_json(resolve(argv(invocation), caller_env(), clean_fixture));
        assert_eq!(json["clean"], json!(expected_clean), "{invocation:?}");
        assert_eq!(
            json["env"],
            json!({"ONLY": "mine"}),
            "inherited env must not appear in show --json: {json}"
        );
    }

    let overridden_child = expect_json(resolve(
        argv(&[
            "agent-wrapper",
            "--no-clean",
            "show",
            "--json",
            "sealed-child",
        ]),
        caller_env(),
        extends_config,
    ));
    assert_eq!(overridden_child["clean"], json!(false));
}

#[test]
fn show_json_renders_a_non_utf8_pass_through_arg_lossily() {
    let mut invocation = argv(&["agent-wrapper", "show", "--json", "bare"]);
    invocation.push(non_utf8());
    let outcome = resolve(invocation, env_of(&[("HOME", "/h")]), show_config);
    let arg = expect_json(outcome)["args"][0].clone();
    assert!(
        arg.as_str().is_some_and(|arg| arg.contains('\u{FFFD}')),
        "a JSON string is text, so the replacement character stands in, got: {arg}"
    );
}

type ConfigReader = fn(&Path) -> Result<String, io::Error>;

#[test]
fn json_errors_keep_the_text_message_and_exit_code() {
    let cases: [(&[&str], ConfigReader); 3] = [
        (&["show", "nope"], show_config),
        (&["show", "anything"], no_config),
        (&["list"], no_config),
    ];
    for (words, reader) in cases {
        let text_argv = [&["agent-wrapper"][..], words].concat();
        let json_argv = [&text_argv[..], &["--json"]].concat();
        let text_error = expect_error(resolve(argv(&text_argv), env_of(&[("HOME", "/h")]), reader));
        let json_error = expect_error(resolve(argv(&json_argv), env_of(&[("HOME", "/h")]), reader));
        assert_eq!(json_error, text_error, "{json_argv:?}");
    }
}
