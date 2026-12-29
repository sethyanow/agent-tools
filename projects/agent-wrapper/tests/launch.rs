#![cfg(unix)]

mod common;
mod scripts;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::{fs, io};

use assert_cmd::prelude::OutputAssertExt;
use common::{isolated, wrapper};
use scripts::write_executable;
use tempfile::TempDir;

const ECHO_HELPER: &str = r#"#!/bin/sh
for a in "$@"; do printf 'ARG:%s\n' "$a"; done
printf 'PROBE=%s\n' "$PROBE"
exit "${HELPER_EXIT:-0}"
"#;

fn configured_wrapper(dir: &Path, config: &str) -> io::Result<Command> {
    fs::write(dir.join("config.yaml"), config)?;
    let mut command = wrapper();
    command.current_dir(dir).args(["--config", "config.yaml"]);
    Ok(command)
}

fn stdout_of(assert: &assert_cmd::assert::Assert) -> &str {
    std::str::from_utf8(&assert.get_output().stdout).expect("expected UTF-8 stdout")
}

fn stderr_of(assert: &assert_cmd::assert::Assert) -> &str {
    std::str::from_utf8(&assert.get_output().stderr).expect("expected UTF-8 stderr")
}

#[test]
fn launch_propagates_argv_env_and_exit_code() -> io::Result<()> {
    let dir = TempDir::new()?;
    write_executable(dir.path(), "echo-helper", ECHO_HELPER)?;
    configured_wrapper(
        dir.path(),
        r"
profiles:
  base:
    command: ./echo-helper
    args: [a1, 'a2 with space']
    env:
      PROBE: from-parent
      HELPER_EXIT: '7'
  child:
    extends: base
    env:
      PROBE: from-child
",
    )?
    .arg("child")
    .env("PROBE", "from-caller")
    .assert()
    .code(7)
    .stdout("ARG:a1\nARG:a2 with space\nPROBE=from-child\n");
    Ok(())
}

#[test]
fn shadowing_profile_warns_on_stderr_and_still_launches() -> io::Result<()> {
    let dir = TempDir::new()?;
    write_executable(dir.path(), "echo-helper", ECHO_HELPER)?;
    let assert = configured_wrapper(
        dir.path(),
        "profiles:\n  path:\n    command: ./echo-helper\n    args: ['through the wrapper']\n",
    )?
    .args(["run", "path"])
    .assert()
    .success()
    .stdout("ARG:through the wrapper\nPROBE=\n");
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("shadows") && stderr.contains("path"),
        "missing shadow warning: {stderr}"
    );
    Ok(())
}

#[test]
fn list_prints_one_line_per_row_to_stdout() -> io::Result<()> {
    let dir = TempDir::new()?;
    let assert = configured_wrapper(
        dir.path(),
        "profiles:\n  alpha:\n    command: first\n  beta:\n    command: second\n",
    )?
    .arg("list")
    .assert()
    .success()
    .stderr("");
    let stdout = stdout_of(&assert);
    let rows: Vec<_> = stdout
        .lines()
        .map(|line| line.split_whitespace().next())
        .collect();
    assert_eq!(
        rows,
        [Some("name"), Some("alpha"), Some("beta")],
        "got: {stdout:?}"
    );
    assert!(
        stdout.ends_with('\n'),
        "last row needs a newline: {stdout:?}"
    );
    Ok(())
}

#[test]
fn list_exits_zero_when_the_reader_closes_the_pipe_early() -> io::Result<()> {
    // Enough rows to overflow the pipe buffer, so the reader closing first
    // is observed as a write error rather than absorbed by the kernel.
    let config_text = (0..5000).fold(String::from("profiles:\n"), |text, i| {
        text + &format!("  p{i}:\n    command: acme-agent\n")
    });
    let dir = TempDir::new()?;
    let mut child = configured_wrapper(dir.path(), &config_text)?
        .arg("list")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    drop(child.stdout.take());
    child.wait_with_output()?.assert().success().stderr("");
    Ok(())
}

const MARKING_HELPER: &str = r#"#!/bin/sh
printf '%s\n' "$PROBE" > launched
printf 'ARG:%s\n' "$@"
"#;

#[test]
fn show_output_is_a_runnable_script_that_does_not_launch() -> io::Result<()> {
    let dir = TempDir::new()?;
    write_executable(dir.path(), "mark-helper", MARKING_HELPER)?;
    let mark = dir.path().join("launched");

    let assert = configured_wrapper(
        dir.path(),
        r"
profiles:
  base:
    command: ./mark-helper
    args: [a1]
    env:
      PROBE: from profile
  probe:
    extends: base
    append_args: ['a2 with space']
",
    )?
    .args(["show", "probe", "extra words"])
    .assert()
    .success();
    let script = stdout_of(&assert);
    assert!(!mark.try_exists()?, "show launched the command: {script}");

    isolated("/bin/sh")
        .current_dir(dir.path())
        .args(["-c", script])
        .assert()
        .success()
        .stdout("ARG:a1\nARG:a2 with space\nARG:extra words\n");
    assert_eq!(fs::read_to_string(mark)?, "from profile\n", "{script}");
    Ok(())
}

#[test]
fn show_output_runs_a_command_that_looks_like_an_assignment() -> io::Result<()> {
    let dir = TempDir::new()?;
    write_executable(dir.path(), "name=helper", ECHO_HELPER)?;
    let assert = configured_wrapper(
        dir.path(),
        "profiles:\n  probe:\n    command: name=helper\n    args: [\"a1\"]\n",
    )?
    .args(["show", "probe"])
    .assert()
    .success();
    isolated("/bin/sh")
        .current_dir(dir.path())
        .args(["-c", stdout_of(&assert)])
        .env("PATH", ".")
        .assert()
        .success()
        .stdout("ARG:a1\nPROBE=\n");
    Ok(())
}

const CLEAN_HELPER: &str = r#"#!/bin/sh
printf 'PROBE=%s\n' "$PROBE"
printf 'SECRET=%s\n' "$SECRET"
printf 'PATH=%s\n' "$PATH"
"#;

#[test]
fn a_clean_launch_inherits_only_path() -> io::Result<()> {
    let dir = TempDir::new()?;
    let bin = dir.path().join("bin");
    fs::create_dir(&bin)?;
    write_executable(&bin, "clean-helper", CLEAN_HELPER)?;
    configured_wrapper(
        dir.path(),
        "profiles:\n  probe:\n    command: clean-helper\n    clean: true\n    \
         env:\n      PROBE: from-profile\n",
    )?
    .env("PATH", "bin")
    .env("SECRET", "leaked")
    .arg("probe")
    .assert()
    .success()
    .stdout("PROBE=from-profile\nSECRET=\nPATH=bin\n");
    Ok(())
}

#[test]
fn a_clean_launch_finds_the_command_on_the_profile_path() -> io::Result<()> {
    let dir = TempDir::new()?;
    for name in ["caller", "profile"] {
        let bin = dir.path().join(name);
        fs::create_dir(&bin)?;
        write_executable(&bin, "clean-helper", &format!("#!/bin/sh\necho {name}\n"))?;
    }
    configured_wrapper(
        dir.path(),
        "profiles:\n  probe:\n    command: clean-helper\n    clean: true\n    \
         env:\n      PATH: profile\n",
    )?
    .env("PATH", "caller")
    .arg("probe")
    .assert()
    .success()
    .stdout("profile\n");
    Ok(())
}

#[test]
fn pasting_a_clean_profile_leaves_the_shell_environment_alone() -> io::Result<()> {
    let dir = TempDir::new()?;
    write_executable(dir.path(), "clean-helper", CLEAN_HELPER)?;
    let assert = configured_wrapper(
        dir.path(),
        "profiles:\n  probe:\n    command: clean-helper\n    clean: true\n    \
         env:\n      PROBE: from profile\n",
    )?
    .env("PATH", ".")
    .args(["show", "probe"])
    .assert()
    .success();
    let script = format!(
        "{}status=$?\nprintf 'SHELL:%s\\n' \"$PROBE\"\nexit \"$status\"\n",
        stdout_of(&assert)
    );

    isolated("/bin/sh")
        .current_dir(dir.path())
        .args(["-c", &script])
        .env("PATH", ".")
        .env("PROBE", "from-shell")
        .env("SECRET", "leaked")
        .assert()
        .success()
        .stdout("PROBE=from profile\nSECRET=\nPATH=.\nSHELL:from-shell\n");
    Ok(())
}

#[test]
fn show_preserves_readonly_variables_and_respects_restricted_paths() -> io::Result<()> {
    let dir = TempDir::new()?;
    let caller_bin = dir.path().join("caller");
    let profile_bin = dir.path().join("profile");
    fs::create_dir(&caller_bin)?;
    fs::create_dir(&profile_bin)?;
    write_executable(
        &caller_bin,
        "route-helper",
        "#!/bin/sh\nprintf 'BIN=caller ROUTE=%s RO_VAR=%s\\n' \"$ROUTE\" \"$RO_VAR\"\n",
    )?;
    write_executable(
        &profile_bin,
        "route-helper",
        "#!/bin/sh\nprintf 'BIN=profile ROUTE=%s\\n' \"$ROUTE\"\n",
    )?;

    let config = r"
profiles:
  normal:
    command: route-helper
    env:
      ROUTE: profile
      RO_VAR: profile-ro
  with-path:
    command: route-helper
    env:
      PATH: profile
      ROUTE: profile
";
    let shown = configured_wrapper(dir.path(), config)?
        .args(["show", "normal"])
        .env("PATH", "caller")
        .assert()
        .success();
    let script = format!(
        "readonly RO_VAR=caller-ro\n{}status=$?\nprintf 'AFTER:%s:%s\\n' \"$ROUTE\" \"$RO_VAR\"\nexit \"$status\"\n",
        stdout_of(&shown)
    );
    isolated("/bin/sh")
        .current_dir(dir.path())
        .args(["-c", &script])
        .env("PATH", "caller")
        .env("ROUTE", "caller")
        .assert()
        .success()
        .stdout("BIN=caller ROUTE=profile RO_VAR=profile-ro\nAFTER:caller:caller-ro\n");

    let shown_path = configured_wrapper(dir.path(), config)?
        .args(["show", "with-path"])
        .env("PATH", "caller")
        .assert()
        .success();
    isolated("/bin/sh")
        .current_dir(dir.path())
        .args(["-c", stdout_of(&shown_path)])
        .env("PATH", "caller")
        .assert()
        .success()
        .stdout("BIN=profile ROUTE=profile\n");
    Ok(())
}

// macOS file systems refuse names that are not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn clean_launch_finds_a_command_in_a_folder_that_is_not_utf8() -> io::Result<()> {
    let dir = TempDir::new()?;
    let bin = dir.path().join(non_utf8());
    fs::create_dir(&bin)?;
    write_executable(&bin, "tool", "#!/bin/sh\necho launched\n")?;
    configured_wrapper(
        dir.path(),
        "profiles:\n  probe:\n    command: tool\n    clean: true\n",
    )?
    .env("PATH", non_utf8())
    .arg("probe")
    .assert()
    .success()
    .stdout("launched\n");
    Ok(())
}

#[test]
fn command_not_found_exits_127_on_stderr() -> io::Result<()> {
    let dir = TempDir::new()?;
    fs::create_dir(dir.path().join("bin"))?;
    let assert = configured_wrapper(
        dir.path(),
        "profiles:\n  ghost:\n    command: missing-helper\n",
    )?
    .env("PATH", "bin")
    .arg("ghost")
    .assert()
    .code(127)
    .stdout("");
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("missing-helper"),
        "missing command not named: {stderr}"
    );
    Ok(())
}

#[test]
fn command_without_exec_permission_exits_126_on_stderr() -> io::Result<()> {
    let dir = TempDir::new()?;
    let helper = dir.path().join("sealed-helper");
    fs::write(&helper, "#!/bin/sh\necho launched\n")?;
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o644))?;
    let assert = configured_wrapper(
        dir.path(),
        "profiles:\n  sealed:\n    command: ./sealed-helper\n",
    )?
    .arg("sealed")
    .assert()
    .code(126)
    .stdout("");
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("sealed-helper"),
        "refused command not named: {stderr}"
    );
    Ok(())
}

fn non_utf8() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(vec![0xff, 0xfe])
}

#[test]
fn non_utf8_profile_name_exits_with_a_usage_error() -> io::Result<()> {
    let dir = TempDir::new()?;
    let assert = configured_wrapper(dir.path(), "profiles: {}\n")?
        .arg(non_utf8())
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("UTF-8"),
        "expected a profile encoding error: {stderr}"
    );
    Ok(())
}

#[test]
fn invalid_inheritance_exits_2_on_stderr_without_launching() -> io::Result<()> {
    let dir = TempDir::new()?;
    write_executable(dir.path(), "mark-helper", MARKING_HELPER)?;
    let assert = configured_wrapper(
        dir.path(),
        "profiles:\n  child:\n    command: ./mark-helper\n    extends: absent\n",
    )?
    .arg("child")
    .assert()
    .code(2)
    .stdout("");
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("child") && stderr.contains("absent"),
        "stderr should name the profile and the missing parent, got: {stderr}"
    );
    assert!(
        !dir.path().join("launched").try_exists()?,
        "invalid profile ran"
    );
    Ok(())
}

#[test]
fn missing_config_exits_2_with_init_hint_on_stderr() -> io::Result<()> {
    let dir = TempDir::new()?;
    let assert = wrapper()
        .current_dir(dir.path())
        .args(["--config", "nowhere.yaml", "anyprofile"])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("agent-wrapper --config=nowhere.yaml init"),
        "stderr should point at init for the missing file, got: {stderr}"
    );
    Ok(())
}
