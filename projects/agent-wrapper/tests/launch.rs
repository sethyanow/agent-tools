#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use assert_cmd::Command;
use tempfile::TempDir;

const ECHO_HELPER: &str = r#"#!/bin/sh
for a in "$@"; do printf 'ARG:%s\n' "$a"; done
printf 'PROBE=%s\n' "$PROBE"
exit "${HELPER_EXIT:-0}"
"#;

fn write_executable(dir: &Path, name: &str, contents: &str) -> std::path::PathBuf {
    let path = dir.join(name);
    fs::write(&path, contents).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

// Every run starts from an empty environment, so nothing from the developer's
// shell reaches the wrapper or anything it launches.
fn wrapper() -> Command {
    let mut command = Command::cargo_bin("agent-wrapper").unwrap();
    command.env_clear();
    command
}

fn stdout_of(assert: &assert_cmd::assert::Assert) -> String {
    String::from_utf8_lossy(&assert.get_output().stdout).to_string()
}

fn stderr_of(assert: &assert_cmd::assert::Assert) -> String {
    String::from_utf8_lossy(&assert.get_output().stderr).to_string()
}

#[test]
fn launch_propagates_argv_env_and_exit_code() {
    let dir = TempDir::new().unwrap();
    let helper = write_executable(dir.path(), "echo-helper", ECHO_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "profiles:\n  probe:\n    command: {}\n    args: [\"a1\", \"a2 with space\"]\n    env:\n      PROBE: from-profile\n      HELPER_EXIT: \"7\"\n",
            helper.display()
        ),
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "probe"])
        .env("PROBE", "inherited-should-lose")
        .assert()
        .code(7);
    let stdout = stdout_of(&assert);
    for needle in ["ARG:a1\n", "ARG:a2 with space\n", "PROBE=from-profile\n"] {
        assert!(
            stdout.contains(needle),
            "stdout missing {needle:?}: {stdout}"
        );
    }
}

#[test]
fn shadowing_profile_warns_on_stderr_and_still_launches() {
    let dir = TempDir::new().unwrap();
    let helper = write_executable(dir.path(), "echo-helper", ECHO_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "profiles:\n  path:\n    command: {}\n    args: [\"through the wrapper\"]\n",
            helper.display()
        ),
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "run", "path"])
        .assert()
        .success();
    assert_eq!(
        stdout_of(&assert),
        "ARG:through the wrapper\nPROBE=\n",
        "the shadowing profile should still launch"
    );
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("shadows"),
        "warning should reach stderr, got: {stderr}"
    );
}

#[test]
fn list_prints_one_line_per_row_to_stdout() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  a:\n    command: claude\n    agent_type: claude\n  b:\n    command: codex\n",
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "list"])
        .assert()
        .success();
    assert!(
        stderr_of(&assert).is_empty(),
        "list should not write to stderr"
    );
    let stdout = stdout_of(&assert);
    assert_eq!(
        stdout.lines().count(),
        3,
        "a header and one row per profile, got: {stdout}"
    );
    assert!(
        stdout.ends_with('\n'),
        "every row ends in a newline, got: {stdout:?}"
    );
}

#[test]
fn list_exits_zero_when_the_reader_closes_the_pipe_early() {
    // Enough rows to overflow the pipe buffer, so the reader closing first
    // is observed as a write error rather than absorbed by the kernel.
    let config_text = (0..5000).fold(String::from("profiles:\n"), |text, i| {
        text + &format!("  p{i}:\n    command: acme-agent\n")
    });
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(&config_path, config_text).unwrap();

    let mut child = std::process::Command::new(assert_cmd::cargo::cargo_bin("agent-wrapper"))
        .env_clear()
        .args(["--config", config_path.to_str().unwrap(), "list"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();

    assert!(
        output.status.success(),
        "a closed reader should be a clean exit, got {:?}",
        output.status
    );
    assert!(
        output.stderr.is_empty(),
        "a closed reader should not print to stderr, got: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

const MARKING_HELPER: &str = r#"#!/bin/sh
echo ran > "$MARK"
for a in "$@"; do printf 'ARG:%s\n' "$a"; done
printf 'PROBE=%s\n' "$PROBE"
"#;

#[test]
fn show_output_is_a_runnable_script_that_does_not_launch() {
    let dir = TempDir::new().unwrap();
    let helper = write_executable(dir.path(), "echo-helper", MARKING_HELPER);
    let mark = dir.path().join("launched");
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "profiles:\n  probe:\n    command: {}\n    args: [\"a1\", \"a2 with space\"]\n    env:\n      PROBE: from profile\n",
            helper.display()
        ),
    )
    .unwrap();

    let assert = wrapper()
        .env("MARK", &mark)
        .args(["--config", config_path.to_str().unwrap(), "show", "probe"])
        .assert()
        .success();
    let script = stdout_of(&assert);
    assert!(
        !mark.exists(),
        "show must not launch the command, got:\n{script}"
    );

    let mut shell = Command::new("/bin/sh");
    let ran = shell
        .env_clear()
        .env("MARK", &mark)
        .args(["-c", &script])
        .assert()
        .success();
    assert_eq!(
        stdout_of(&ran),
        "ARG:a1\nARG:a2 with space\nPROBE=from profile\n",
        "the pasted script should reproduce the launch"
    );
    assert!(mark.exists(), "the pasted script should launch the command");
}

#[test]
fn show_output_runs_a_command_that_looks_like_an_assignment() {
    let dir = TempDir::new().unwrap();
    write_executable(dir.path(), "name=helper", ECHO_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  probe:\n    command: name=helper\n    args: [\"a1\"]\n",
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "show", "probe"])
        .assert()
        .success();
    let ran = Command::new("/bin/sh")
        .args(["-c", &stdout_of(&assert)])
        .env_clear()
        .env("PATH", dir.path())
        .assert()
        .success();
    assert_eq!(stdout_of(&ran), "ARG:a1\nPROBE=\n");
}

const CLEAN_HELPER: &str = r#"#!/bin/sh
printf 'PROBE=%s\n' "$PROBE"
printf 'SECRET=%s\n' "$SECRET"
printf 'PATH=%s\n' "$PATH"
"#;

#[test]
fn a_clean_launch_inherits_only_path() {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    write_executable(&bin, "clean-helper", CLEAN_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  probe:\n    command: clean-helper\n    clean: true\n    \
         env:\n      PROBE: from-profile\n",
    )
    .unwrap();

    let assert = wrapper()
        .env("PATH", &bin)
        .env("SECRET", "leaked")
        .args(["--config", config_path.to_str().unwrap(), "probe"])
        .assert()
        .success();
    assert_eq!(
        stdout_of(&assert),
        format!("PROBE=from-profile\nSECRET=\nPATH={}\n", bin.display())
    );
}

#[test]
fn a_clean_launch_finds_the_command_on_the_profile_path() {
    let dir = TempDir::new().unwrap();
    let [caller, profile] = ["caller", "profile"].map(|name| {
        let bin = dir.path().join(name);
        fs::create_dir(&bin).unwrap();
        write_executable(&bin, "clean-helper", &format!("#!/bin/sh\necho {name}\n"));
        bin
    });
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "profiles:\n  probe:\n    command: clean-helper\n    clean: true\n    \
             env:\n      PATH: {}\n",
            profile.display()
        ),
    )
    .unwrap();

    let assert = wrapper()
        .env("PATH", &caller)
        .args(["--config", config_path.to_str().unwrap(), "probe"])
        .assert()
        .success();
    assert_eq!(stdout_of(&assert), "profile\n");
}

#[test]
fn show_output_of_a_clean_profile_runs_the_same_and_leaves_the_shell_alone() {
    let dir = TempDir::new().unwrap();
    write_executable(dir.path(), "clean-helper", CLEAN_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  probe:\n    command: clean-helper\n    clean: true\n    \
         env:\n      PROBE: from profile\n",
    )
    .unwrap();
    let path = dir.path().display().to_string();

    let assert = wrapper()
        .env("PATH", &path)
        .args(["--config", config_path.to_str().unwrap(), "show", "probe"])
        .assert()
        .success();
    let script =
        stdout_of(&assert) + "status=$?\nprintf 'SHELL:%s\\n' \"$PROBE\"\nexit \"$status\"\n";

    let mut shell = Command::new("/bin/sh");
    let ran = shell
        .args(["-c", &script])
        .env_clear()
        .env("PATH", &path)
        .env("PROBE", "from-shell")
        .env("SECRET", "leaked")
        .assert()
        .success();
    assert_eq!(
        stdout_of(&ran),
        format!("PROBE=from profile\nSECRET=\nPATH={path}\nSHELL:from-shell\n")
    );
}

#[test]
fn show_output_of_a_normal_profile_preserves_caller_shell_readonly_vars_and_restricted_path() {
    let dir = TempDir::new().unwrap();
    let caller_bin = dir.path().join("caller");
    let profile_bin = dir.path().join("profile");
    fs::create_dir(&caller_bin).unwrap();
    fs::create_dir(&profile_bin).unwrap();
    write_executable(
        &caller_bin,
        "route-helper",
        "#!/bin/sh\nprintf 'BIN=caller ROUTE=%s RO_VAR=%s\\n' \"$ROUTE\" \"$RO_VAR\"\n",
    );
    write_executable(
        &profile_bin,
        "route-helper",
        "#!/bin/sh\nprintf 'BIN=profile ROUTE=%s\\n' \"$ROUTE\"\n",
    );

    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "profiles:\n  normal:\n    command: route-helper\n    env:\n      ROUTE: profile\n      RO_VAR: profile-ro\n  \
             with-path:\n    command: route-helper\n    env:\n      PATH: {}\n      ROUTE: profile\n",
            profile_bin.display()
        ),
    )
    .unwrap();

    let shown = stdout_of(
        &wrapper()
            .args(["--config", config_path.to_str().unwrap(), "show", "normal"])
            .env_clear()
            .env("PATH", &caller_bin)
            .assert()
            .success(),
    );
    let script = format!(
        "readonly RO_VAR=caller-ro\n{shown}status=$?\nprintf 'AFTER:%s:%s\\n' \"$ROUTE\" \"$RO_VAR\"\nexit \"$status\"\n"
    );
    let ran = Command::new("/bin/sh")
        .args(["-c", &script])
        .env_clear()
        .env("PATH", &caller_bin)
        .env("ROUTE", "caller")
        .assert()
        .success();
    assert_eq!(
        stdout_of(&ran),
        "BIN=caller ROUTE=profile RO_VAR=profile-ro\nAFTER:caller:caller-ro\n"
    );

    let shown_path = stdout_of(
        &wrapper()
            .args([
                "--config",
                config_path.to_str().unwrap(),
                "show",
                "with-path",
            ])
            .env_clear()
            .env("PATH", &caller_bin)
            .assert()
            .success(),
    );
    let ran_path = Command::new("/bin/sh")
        .args(["-c", &shown_path])
        .env_clear()
        .env("PATH", &caller_bin)
        .assert()
        .success();
    assert_eq!(stdout_of(&ran_path), "BIN=profile ROUTE=profile\n");
}

// macOS file systems refuse names that are not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn clean_launch_finds_a_command_in_a_folder_that_is_not_utf8() {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join(non_utf8());
    fs::create_dir(&bin).unwrap();
    write_executable(&bin, "tool", "#!/bin/sh\necho launched\n");
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  probe:\n    command: tool\n    clean: true\n",
    )
    .unwrap();

    let assert = wrapper()
        .env("PATH", &bin)
        .args(["--config", config_path.to_str().unwrap(), "probe"])
        .assert()
        .success();
    assert_eq!(stdout_of(&assert), "launched\n");
}

#[test]
fn command_not_found_exits_127_on_stderr() {
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  ghost:\n    command: definitely-not-a-real-command-8f3a\n",
    )
    .unwrap();

    let assert = wrapper()
        .env("PATH", &bin)
        .args(["--config", config_path.to_str().unwrap(), "ghost"])
        .assert()
        .code(127);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("definitely-not-a-real-command-8f3a"),
        "stderr should name the missing command, got: {stderr}"
    );
    let stdout = stdout_of(&assert);
    assert!(stdout.is_empty(), "stdout should stay clean, got: {stdout}");
}

#[test]
fn command_without_exec_permission_exits_126_on_stderr() {
    let dir = TempDir::new().unwrap();
    let helper = dir.path().join("sealed-helper");
    fs::write(&helper, "#!/bin/sh\necho launched\n").unwrap();
    fs::set_permissions(&helper, fs::Permissions::from_mode(0o644)).unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!("profiles:\n  ghost:\n    command: {}\n", helper.display()),
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "ghost"])
        .assert()
        .code(126);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("sealed-helper"),
        "stderr should name the command it could not run, got: {stderr}"
    );
    let stdout = stdout_of(&assert);
    assert!(stdout.is_empty(), "stdout should stay clean, got: {stdout}");
}

#[test]
fn non_utf8_inherited_env_does_not_abort() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let bad = OsString::from_vec(vec![0xff, 0xfe]);
    let assert = wrapper()
        .arg("version")
        .env("BADVAR", bad)
        .assert()
        .success();
    let stdout = stdout_of(&assert);
    assert!(
        stdout.contains(env!("CARGO_PKG_VERSION")),
        "should still print the version, got: {stdout}"
    );
}

#[test]
fn non_utf8_argv_does_not_abort() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(&config_path, "profiles:\n  demo:\n    command: /bin/echo\n").unwrap();

    let bad = OsString::from_vec(vec![0xff, 0xfe]);
    let assert = wrapper()
        .args([
            OsString::from("--config"),
            config_path.into_os_string(),
            bad,
        ])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        !stderr.contains("panicked"),
        "should fail gracefully, not panic, got: {stderr}"
    );
}

const BYTES_HELPER: &str = r#"#!/bin/sh
printf 'ENV:%s\n' "$BADVAR"
for a in "$@"; do printf 'ARG:%s\n' "$a"; done
"#;

const NON_UTF8: &[u8] = &[0xff, 0xfe];

fn non_utf8() -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(NON_UTF8.to_vec())
}

fn bytes_probe_config() -> (TempDir, std::path::PathBuf) {
    let dir = TempDir::new().unwrap();
    let helper = write_executable(dir.path(), "bytes-helper", BYTES_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!("profiles:\n  probe:\n    command: {}\n", helper.display()),
    )
    .unwrap();
    (dir, config_path)
}

fn assert_bytes_unchanged(stdout: &[u8], label: &[u8]) {
    let contains = |needle: &[u8]| stdout.windows(needle.len()).any(|w| w == needle);
    let expected = [label, NON_UTF8, b"\n"].concat();
    assert!(
        contains(&expected),
        "bytes must arrive unchanged, got: {stdout:?}"
    );
    assert!(
        !contains("\u{FFFD}".as_bytes()),
        "bytes must not be lossily converted, got: {stdout:?}"
    );
}

#[test]
fn non_utf8_inherited_env_reaches_the_child_byte_for_byte() {
    let (_dir, config_path) = bytes_probe_config();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "probe"])
        .env("BADVAR", non_utf8())
        .assert()
        .success();
    assert_bytes_unchanged(&assert.get_output().stdout, b"ENV:");
}

#[test]
fn non_utf8_pass_through_arg_reaches_the_child_byte_for_byte() {
    let (_dir, config_path) = bytes_probe_config();

    let assert = wrapper()
        .args([
            "--config".into(),
            config_path.into_os_string(),
            "probe".into(),
            non_utf8(),
        ])
        .assert()
        .success();
    assert_bytes_unchanged(&assert.get_output().stdout, b"ARG:");
}

#[test]
fn launching_an_extending_profile_execs_the_resolved_profile() {
    let dir = TempDir::new().unwrap();
    let helper = write_executable(dir.path(), "echo-helper", ECHO_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "profiles:\n  base:\n    command: {}\n    args: [\"a1\", \"a2 with space\"]\n    \
             env:\n      PROBE: from-parent\n      HELPER_EXIT: \"7\"\n  \
             child:\n    extends: base\n    env:\n      PROBE: from-child\n",
            helper.display()
        ),
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "child"])
        .assert()
        .code(7);
    let stdout = stdout_of(&assert);
    for needle in ["ARG:a1\n", "ARG:a2 with space\n", "PROBE=from-child\n"] {
        assert!(
            stdout.contains(needle),
            "the resolved profile should reach the child process, missing {needle:?}: {stdout}"
        );
    }
}

#[test]
fn invalid_inheritance_exits_2_on_stderr_without_launching() {
    let dir = TempDir::new().unwrap();
    let helper = write_executable(dir.path(), "echo-helper", ECHO_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "profiles:\n  base:\n    command: {}\n  child:\n    extends: absent\n",
            helper.display()
        ),
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "child"])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("'child'") && stderr.contains("'absent'"),
        "stderr should name the profile and the parent it cannot find, got: {stderr}"
    );
    let stdout = stdout_of(&assert);
    assert!(stdout.is_empty(), "nothing should launch, got: {stdout}");
}

#[test]
fn missing_config_exits_2_with_init_hint_on_stderr() {
    let dir = TempDir::new().unwrap();
    let missing = dir.path().join("nowhere.yaml");

    let assert = wrapper()
        .args(["--config", missing.to_str().unwrap(), "anyprofile"])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("nowhere.yaml") && stderr.contains("init"),
        "stderr should name the missing config and point at init, got: {stderr}"
    );
}
