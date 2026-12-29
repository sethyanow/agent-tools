#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use assert_cmd::Command;
use serde_json::Value;
use tempfile::TempDir;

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

fn in_sandbox<'a>(command: &'a mut Command, dir: &Path, bin: &Path) -> &'a mut Command {
    command
        .env("HOME", dir.join("home"))
        .env("XDG_CONFIG_HOME", dir.join("xdg"))
        .env("PATH", bin)
        .current_dir(dir)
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
fn init_writes_a_config_that_show_renders_for_a_child_profile() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    let config = config_path.to_str().unwrap();

    wrapper()
        .args(["--config", config, "init"])
        .assert()
        .success();

    let rows: Vec<Value> = serde_json::from_slice(
        &wrapper()
            .args(["--config", config, "list", "--json"])
            .assert()
            .success()
            .get_output()
            .stdout,
    )
    .unwrap();
    let child = rows
        .iter()
        .find(|row| !row["extends"].is_null())
        .expect("the example should include a child profile");
    let name = child["name"].as_str().unwrap();
    let command = child["command"].as_str().unwrap();

    let shown = stdout_of(
        &wrapper()
            .args(["--config", config, "show", name])
            .assert()
            .success(),
    );
    assert!(
        shown.split_whitespace().any(|word| word == command),
        "{name} should show the command it inherits, {command:?}, got:\n{shown}"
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
fn init_force_replaces_an_existing_config_and_keeps_its_permissions() {
    let dir = TempDir::new().unwrap();
    let config_path = dir.path().join("config.yaml");
    fs::write(&config_path, "# old config\n").unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o640)).unwrap();

    wrapper()
        .args(["--config", config_path.to_str().unwrap(), "init", "--force"])
        .assert()
        .success();

    let written = fs::read_to_string(&config_path).unwrap();
    assert!(
        written.contains("profiles:") && !written.contains("# old config"),
        "file should now be the template, got:\n{written}"
    );
    assert_eq!(mode_of(&config_path), 0o640);
}

fn mode_of(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn init_creates_a_config_that_only_its_owner_can_open() {
    let bin = assert_cmd::cargo::cargo_bin("agent-wrapper");
    for args in [&["init"][..], &["init", "--force"][..]] {
        let dir = TempDir::new().unwrap();
        let config_path = dir.path().join("config.yaml");

        // Under a private umask every new file is 0600, which would hide a
        // permissive mode. Only this child gets the permissive mask.
        Command::new("/bin/sh")
            .env_clear()
            .args(["-c", "umask 022; exec \"$0\" \"$@\""])
            .arg(&bin)
            .arg("--config")
            .arg(&config_path)
            .args(args)
            .assert()
            .success();

        assert_eq!(mode_of(&config_path), 0o600, "{args:?}");
    }
}

#[test]
fn init_on_a_dangling_link_names_the_custom_config_in_its_hint() {
    let dir = TempDir::new().unwrap();
    symlink(
        dir.path().join("missing.yaml"),
        dir.path().join("config.yaml"),
    )
    .unwrap();

    let assert = wrapper()
        .current_dir(dir.path())
        .args(["--config", "config.yaml", "init"])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(
        stderr.contains("`agent-wrapper --config=config.yaml init --force`"),
        "got: {stderr}"
    );
}

#[test]
fn init_hint_for_leading_dash_config_works_when_pasted() {
    let dir = TempDir::new().unwrap();
    let dash_path = dir.path().join("-team.yaml");
    fs::write(&dash_path, "# existing\n").unwrap();
    let default_path = dir.path().join("xdg/agent-wrapper/config.yaml");
    fs::create_dir_all(default_path.parent().unwrap()).unwrap();
    let default = "# the default config must survive a pasted hint\n";
    fs::write(&default_path, default).unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    symlink(
        assert_cmd::cargo::cargo_bin("agent-wrapper"),
        bin.join("agent-wrapper"),
    )
    .unwrap();

    let assert = in_sandbox(&mut wrapper(), dir.path(), &bin)
        .args(["--config=-team.yaml", "init"])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    let hint = stderr
        .split('`')
        .nth(1)
        .unwrap_or_else(|| panic!("expected backticked hint, got: {stderr}"));

    let mut shell = Command::new("/bin/sh");
    in_sandbox(&mut shell, dir.path(), &bin)
        .args(["-c", hint])
        .assert()
        .success();

    assert!(
        fs::read_to_string(&dash_path)
            .unwrap()
            .contains("profiles:")
    );
    assert_eq!(fs::read_to_string(&default_path).unwrap(), default);
}

// macOS file systems refuse names that are not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn init_on_non_utf8_dangling_link_omits_lossy_overwrite_hint() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = TempDir::new().unwrap();
    let mut link_name = b"link-".to_vec();
    link_name.push(0xff);
    link_name.extend_from_slice(b".yaml");
    let link = OsString::from_vec(link_name);
    symlink(dir.path().join("missing.yaml"), dir.path().join(&link)).unwrap();

    let assert = wrapper()
        .current_dir(dir.path())
        .args([OsString::from("--config"), link, OsString::from("init")])
        .assert()
        .code(2);
    let stderr = stderr_of(&assert);
    assert!(stderr.contains("config already exists"), "got: {stderr}");
    assert!(
        !stderr.contains("init") && !stderr.contains("--force"),
        "dangling non-UTF-8 link must omit lossy overwrite hint, got: {stderr}"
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
        .arg("path")
        .env("XDG_CONFIG_HOME", "/x")
        .assert()
        .success();
    assert_eq!(stdout_of(&assert), "/x/agent-wrapper/config.yaml\n");
}
