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

fn wrapper() -> Command {
    Command::cargo_bin("agent-wrapper").unwrap()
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
        format!("profiles:\n  path:\n    command: {}\n", helper.display()),
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "run", "path"])
        .assert()
        .success();
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("shadows"),
        "warning should reach stderr, got: {stderr}"
    );
    let stdout = stdout_of(&assert);
    assert!(
        !stdout.contains("shadows"),
        "warning must not pollute stdout, got: {stdout}"
    );
}

#[test]
fn list_prints_the_header_and_columns_and_an_unmatched_filter_keeps_the_header() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  a:\n    command: claude\n    agent_type: claude\n  b:\n    command: codex\n",
    )
    .unwrap();
    let config = config_path.to_str().unwrap();

    let assert = wrapper()
        .args(["--config", config, "list"])
        .assert()
        .success();
    let stdout = stdout_of(&assert);
    assert_eq!(
        stdout,
        "name  agent_type  command  extends\n\
         a     claude      claude   none\n\
         b     none        codex    none\n",
        "list should print the header and aligned rows, got: {stdout}"
    );

    let assert = wrapper()
        .args(["--config", config, "list", "--type", "nomatch"])
        .assert()
        .success();
    let stdout = stdout_of(&assert);
    assert_eq!(
        stdout, "name  agent_type  command  extends\n",
        "an unmatched filter should print the header alone, got: {stdout:?}"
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

#[test]
fn show_output_is_a_runnable_script_that_does_not_launch() {
    let dir = TempDir::new().unwrap();
    let helper = write_executable(dir.path(), "echo-helper", ECHO_HELPER);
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
        .args(["--config", config_path.to_str().unwrap(), "show", "probe"])
        .assert()
        .success();
    let script = stdout_of(&assert);
    assert!(
        !script.contains("ARG:") && !script.contains("PROBE=from profile\n"),
        "show must not launch the command, got:\n{script}"
    );
    assert!(
        script.starts_with("export PROBE='from profile'\n"),
        "env must be exported so a pasted command inherits it, got:\n{script}"
    );

    let ran = Command::new("sh").arg("-c").arg(&script).assert().success();
    let ran_stdout = stdout_of(&ran);
    for needle in ["ARG:a1\n", "ARG:a2 with space\n", "PROBE=from profile\n"] {
        assert!(
            ran_stdout.contains(needle),
            "the pasted script should reproduce the launch, missing {needle:?}: {ran_stdout}"
        );
    }
}

#[test]
fn show_output_of_an_extending_profile_is_a_runnable_script() {
    let dir = TempDir::new().unwrap();
    let helper = write_executable(dir.path(), "echo-helper", ECHO_HELPER);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        format!(
            "profiles:\n  base:\n    command: {}\n    args: [\"a1\"]\n  \
             child:\n    extends: base\n    env:\n      PROBE: from child\n",
            helper.display()
        ),
    )
    .unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "show", "child"])
        .assert()
        .success();
    let script = stdout_of(&assert);
    assert!(
        script.ends_with("\n\n# extends: base\n"),
        "the parent line must be a comment, got:\n{script}"
    );

    let ran = Command::new("sh").arg("-c").arg(&script).assert().success();
    let ran_stdout = stdout_of(&ran);
    for needle in ["ARG:a1\n", "PROBE=from child\n"] {
        assert!(
            ran_stdout.contains(needle),
            "the pasted script should reproduce the launch, missing {needle:?}: {ran_stdout}"
        );
    }
}

#[test]
fn clean_launch_resolves_binary_via_path_then_wipes_the_environment() {
    // PATH is not probed: /bin/sh synthesizes a default PATH when none is
    // inherited, so it never reads empty.
    let helper_src = "#!/bin/sh\n\
                      printf 'PROBE=%s\\n' \"$PROBE\"\n\
                      printf 'SECRET=%s\\n' \"$SECRET\"\n";
    let dir = TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    write_executable(&bin, "clean-helper", helper_src);
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  probe:\n    command: clean-helper\n    clean: true\n    \
         env:\n      PROBE: from-profile\n",
    )
    .unwrap();

    let assert = wrapper()
        .env_clear()
        .env("PATH", bin.to_str().unwrap())
        .env("SECRET", "leaked")
        .args(["--config", config_path.to_str().unwrap(), "probe"])
        .assert()
        .success();
    let stdout = stdout_of(&assert);
    assert!(
        stdout.contains("PROBE=from-profile\n"),
        "the declared env should reach the helper, got: {stdout}"
    );
    assert!(
        !stdout.contains("leaked") && stdout.contains("SECRET=\n"),
        "an inherited var must not survive a clean launch, got: {stdout}"
    );
}

#[test]
fn clean_launch_searches_relative_path_entries_from_the_current_directory() {
    let dir = TempDir::new().unwrap();
    let cwd = dir.path().canonicalize().unwrap();
    write_executable(&cwd, "tool", "#!/bin/sh\necho from-cwd\n");
    fs::create_dir(cwd.join("sub")).unwrap();
    write_executable(&cwd.join("sub"), "tool", "#!/bin/sh\necho from-sub\n");
    let config_path = cwd.join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  probe:\n    command: tool\n    clean: true\n",
    )
    .unwrap();

    for (path, expected) in [
        ("", "from-cwd\n"),
        (".", "from-cwd\n"),
        ("sub", "from-sub\n"),
        ("./sub", "from-sub\n"),
    ] {
        let assert = wrapper()
            .current_dir(&cwd)
            .env("PATH", path)
            .args(["--config", config_path.to_str().unwrap(), "probe"])
            .assert()
            .success();
        assert_eq!(stdout_of(&assert), expected, "PATH={path:?}");
    }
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
fn clean_launch_works_when_the_current_directory_is_gone() {
    let dir = TempDir::new().unwrap();
    let gone = dir.path().join("gone");
    fs::create_dir(&gone).unwrap();
    write_executable(dir.path(), "tool", "#!/bin/sh\necho launched\n");
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  probe:\n    command: tool\n    clean: true\n",
    )
    .unwrap();

    let assert = Command::new("/bin/sh")
        .args([
            "-c",
            r#"cd "$1" && /bin/rmdir "$1" && exec "$2" --config "$3" probe"#,
            "sh",
        ])
        .args([
            gone.as_os_str(),
            assert_cmd::cargo::cargo_bin("agent-wrapper").as_os_str(),
            config_path.as_os_str(),
        ])
        .env("PATH", dir.path())
        .assert()
        .success();
    assert_eq!(stdout_of(&assert), "launched\n");
}

#[test]
fn command_not_found_exits_127_on_stderr() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(
        &config_path,
        "profiles:\n  ghost:\n    command: definitely-not-a-real-command-8f3a\n",
    )
    .unwrap();

    let assert = wrapper()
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
    assert_eq!(
        stderr_of(&assert).trim_end(),
        "invalid config: profile 'child' extends unknown profile 'absent'"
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
        stderr.contains("init"),
        "stderr should point at init, got: {stderr}"
    );
}
