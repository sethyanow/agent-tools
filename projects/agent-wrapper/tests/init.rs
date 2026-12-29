#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use assert_cmd::Command;
use tempfile::TempDir;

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
fn init_writes_config_and_creates_missing_parent_folders() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("deeply/nested/config.yaml");

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "init"])
        .assert()
        .success();
    assert!(
        stderr_of(&assert).contains(config_path.to_str().unwrap()),
        "confirmation should name the written path on stderr"
    );
    assert!(
        stdout_of(&assert).is_empty(),
        "stdout stays clean for piping"
    );

    let written = fs::read_to_string(&config_path).unwrap();
    assert!(
        written.contains("profiles:"),
        "written file should be the template, got:\n{written}"
    );

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap()])
        .assert()
        .success();
    let stdout = stdout_of(&assert);
    assert!(
        stdout.contains("claude"),
        "bare invocation should list the template's profiles, got: {stdout}"
    );
}

#[test]
fn init_writes_a_child_profile_that_shows_its_inherited_command() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    let config_path = config_path.to_str().unwrap();

    wrapper()
        .args(["--config", config_path, "init"])
        .assert()
        .success();

    let assert = wrapper()
        .args(["--config", config_path, "show", "glm"])
        .assert()
        .success();
    let stdout = stdout_of(&assert);
    assert!(
        stdout.starts_with("command -p env ANTHROPIC_AUTH_TOKEN='<your_api_key>' "),
        "glm should inherit the proxy env, got:\n{stdout}"
    );
    assert!(
        stdout.contains(" ANTHROPIC_DEFAULT_OPUS_MODEL=GLM-5.3 "),
        "glm should add its own model mapping, got:\n{stdout}"
    );
    assert!(
        stdout.ends_with(" claude --model opus --effort high\n"),
        "glm should run the parent's command with its own args, got:\n{stdout}"
    );
}

#[test]
fn init_writes_to_the_xdg_default_when_no_config_flag() {
    let dir = TempDir::new().unwrap();

    wrapper()
        .arg("init")
        .env("XDG_CONFIG_HOME", dir.path())
        .assert()
        .success();

    let expected = dir.path().join("agent-wrapper/config.yaml");
    assert!(
        expected.is_file(),
        "config should land at the XDG default, missing: {}",
        expected.display()
    );
}

#[test]
fn init_aborts_on_existing_config_and_leaves_it_untouched() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(&config_path, "# precious existing config\n").unwrap();

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "init"])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("--force"),
        "warning should point at --force, got: {stderr}"
    );
    assert_eq!(
        fs::read_to_string(&config_path).unwrap(),
        "# precious existing config\n",
        "existing config must not be clobbered"
    );
}

#[test]
fn init_force_overwrites_an_existing_config() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(&config_path, "# old config\n").unwrap();

    wrapper()
        .args(["--config", config_path.to_str().unwrap(), "init", "--force"])
        .assert()
        .success();

    let written = fs::read_to_string(&config_path).unwrap();
    assert!(
        written.contains("profiles:") && !written.contains("# old config"),
        "file should now be the template, got:\n{written}"
    );
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn init_creates_a_config_that_only_its_owner_can_open() {
    for args in [&["init"][..], &["init", "--force"][..]] {
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.yaml");

        wrapper()
            .args(["--config", config_path.to_str().unwrap()])
            .args(args)
            .assert()
            .success();

        assert_eq!(mode_of(&config_path), 0o600, "{args:?}");
    }
}

#[test]
fn init_force_keeps_the_permissions_of_an_existing_config() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(&config_path, "# old config\n").unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o640)).unwrap();

    wrapper()
        .args(["--config", config_path.to_str().unwrap(), "init", "--force"])
        .assert()
        .success();

    assert_eq!(mode_of(&config_path), 0o640);
}

#[test]
fn init_on_a_dangling_link_names_the_custom_config_in_its_hint() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    symlink(dir.path().join("missing.yaml"), &config_path).unwrap();
    let config = config_path.to_str().unwrap();

    let assert = wrapper()
        .args(["--config", config, "init"])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains(&format!("`agent-wrapper --config={config} init --force`")),
        "got: {stderr}"
    );
}

#[test]
fn init_hint_for_leading_dash_config_works_when_run() {
    let dir = TempDir::new().unwrap();
    let dash_path = dir.path().join("-team.yaml");
    fs::write(&dash_path, "# existing\n").unwrap();
    fs::set_permissions(&dash_path, fs::Permissions::from_mode(0o640)).unwrap();

    let assert = wrapper()
        .current_dir(dir.path())
        .args(["--config=-team.yaml", "init"])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("`agent-wrapper --config=-team.yaml init --force`"),
        "got: {stderr}"
    );

    wrapper()
        .current_dir(dir.path())
        .args(["--config=-team.yaml", "init", "--force"])
        .assert()
        .success();
    assert!(
        fs::read_to_string(&dash_path)
            .unwrap()
            .contains("profiles:")
    );
    assert_eq!(mode_of(&dash_path), 0o640);
}

// macOS file systems refuse names that are not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn init_on_non_utf8_config_omits_lossy_overwrite_hint() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = TempDir::new().unwrap();
    let mut raw_name = b"cfg-".to_vec();
    raw_name.push(0xff);
    raw_name.extend_from_slice(b".yaml");
    let bad_path = dir.path().join(OsString::from_vec(raw_name));
    let fffd_path = dir.path().join("cfg-\u{FFFD}.yaml");
    fs::write(&bad_path, "# raw-byte\n").unwrap();
    fs::write(&fffd_path, "# fffd-sibling\n").unwrap();

    let assert = wrapper()
        .args([
            OsString::from("--config"),
            bad_path.as_os_str().to_os_string(),
            OsString::from("init"),
        ])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(stderr.contains("config already exists"), "got: {stderr}");
    assert!(
        !stderr.contains("agent-wrapper") && !stderr.contains("--force"),
        "must not print a lossy overwrite command, got: {stderr}"
    );
    assert_eq!(fs::read(&bad_path).unwrap(), b"# raw-byte\n");
    assert_eq!(fs::read(&fffd_path).unwrap(), b"# fffd-sibling\n");

    let mut link_name = b"link-".to_vec();
    link_name.push(0xff);
    link_name.extend_from_slice(b".yaml");
    let dangling_path = dir.path().join(OsString::from_vec(link_name));
    symlink(dir.path().join("missing.yaml"), &dangling_path).unwrap();
    let assert = wrapper()
        .args([
            OsString::from("--config"),
            dangling_path.as_os_str().to_os_string(),
            OsString::from("init"),
        ])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(stderr.contains("config already exists"), "got: {stderr}");
    assert!(
        !stderr.contains("agent-wrapper") && !stderr.contains("--force"),
        "dangling non-UTF-8 link must also omit lossy overwrite hint, got: {stderr}"
    );
}

#[test]
fn init_force_with_a_file_blocking_the_parent_folder_is_an_os_error() {
    let dir = TempDir::new().unwrap();
    let blocker = dir.path().join("blocker");
    fs::write(&blocker, "a file where a folder must go\n").unwrap();
    let config_path = blocker.join("config.yaml");

    let assert = wrapper()
        .args(["--config", config_path.to_str().unwrap(), "init", "--force"])
        .assert()
        .code(1);
    let stderr = stderr_of(&assert);
    assert!(
        !stderr.contains("--force"),
        "--force cannot fix a blocked parent folder, got: {stderr}"
    );
    assert!(
        stderr.contains("cannot write"),
        "failure should read as a write error, got: {stderr}"
    );
}

#[test]
fn path_prints_the_resolved_config_path() {
    let assert = wrapper()
        .args(["--config", "/tmp/wherever.yaml", "path"])
        .assert()
        .success();
    assert_eq!(stdout_of(&assert), "/tmp/wherever.yaml\n");

    let assert = wrapper()
        .arg("path")
        .env("XDG_CONFIG_HOME", "/x")
        .assert()
        .success();
    assert_eq!(stdout_of(&assert), "/x/agent-wrapper/config.yaml\n");
}
