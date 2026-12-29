#![cfg(unix)]

mod common;

use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::{fs, io};

use agent_wrapper::Config;
use assert_cmd::cargo::cargo_bin;
use assert_cmd::prelude::OutputAssertExt;
use common::{isolated, wrapper};
use tempfile::TempDir;

fn assert_has_profiles(path: &Path) {
    let config = Config::load(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    assert!(
        !config.profiles().is_empty(),
        "no profiles in {}",
        path.display()
    );
}

#[test]
fn init_writes_config_and_creates_missing_parent_folders() -> io::Result<()> {
    let dir = TempDir::new()?;
    let config_path = dir.path().join("deeply/nested/config.yaml");

    let assert = wrapper()
        .arg("--config")
        .arg(&config_path)
        .arg("init")
        .assert()
        .success()
        .stdout("");
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr);
    assert!(
        stderr.contains(config_path.to_string_lossy().as_ref()),
        "confirmation should name the written path, got: {stderr}"
    );
    assert_has_profiles(&config_path);
    Ok(())
}

#[test]
fn init_writes_to_the_xdg_default_when_no_config_flag() -> io::Result<()> {
    let dir = TempDir::new()?;

    wrapper()
        .arg("init")
        .env("XDG_CONFIG_HOME", dir.path())
        .assert()
        .success();

    assert_has_profiles(&dir.path().join("agent-wrapper/config.yaml"));
    Ok(())
}

#[test]
fn init_aborts_on_existing_config_and_leaves_it_untouched() -> io::Result<()> {
    let dir = TempDir::new()?;
    let config_path = dir.path().join("config.yaml");
    fs::write(&config_path, "# precious existing config\n")?;

    let assert = wrapper()
        .current_dir(dir.path())
        .args(["--config", "config.yaml", "init"])
        .assert()
        .code(2);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr);
    assert!(
        stderr.contains("--force"),
        "warning should point at --force, got: {stderr}"
    );
    assert_eq!(
        fs::read_to_string(&config_path)?,
        "# precious existing config\n",
        "existing config must not be clobbered"
    );
    Ok(())
}

#[test]
fn init_force_replaces_an_existing_config_and_keeps_its_permissions() -> io::Result<()> {
    let dir = TempDir::new()?;
    let config_path = dir.path().join("config.yaml");
    let mut init = wrapper();
    init.arg("--config").arg(&config_path).arg("init");
    init.assert().success();
    fs::OpenOptions::new()
        .append(true)
        .open(&config_path)?
        .write_all(b"\n# old settings\n")?;
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o640))?;

    init.arg("--force").assert().success();

    assert_has_profiles(&config_path);
    assert!(
        !fs::read_to_string(&config_path)?.contains("# old settings"),
        "init --force left the end of the old file in place"
    );
    assert_eq!(mode_of(&config_path)?, 0o640);
    Ok(())
}

fn mode_of(path: &Path) -> io::Result<u32> {
    Ok(fs::metadata(path)?.permissions().mode() & 0o777)
}

#[test]
fn init_creates_a_config_that_only_its_owner_can_open() -> io::Result<()> {
    for args in [&["init"][..], &["init", "--force"][..]] {
        let dir = TempDir::new()?;
        let config_path = dir.path().join("config.yaml");

        isolated("/bin/sh")
            .args(["-c", r#"umask 022 && exec "$0" "$@""#])
            .arg(cargo_bin!())
            .arg("--config")
            .arg(&config_path)
            .args(args)
            .assert()
            .success();

        assert_eq!(mode_of(&config_path)?, 0o600, "{args:?}");
    }
    Ok(())
}

#[test]
fn init_on_a_dangling_link_names_the_custom_config_in_its_hint() -> io::Result<()> {
    let dir = TempDir::new()?;
    symlink("missing.yaml", dir.path().join("config.yaml"))?;

    let assert = wrapper()
        .current_dir(dir.path())
        .args(["--config", "config.yaml", "init"])
        .assert()
        .code(2);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr);
    assert!(
        stderr.contains("`agent-wrapper --config=config.yaml init --force`"),
        "got: {stderr}"
    );
    Ok(())
}

#[test]
fn init_hint_for_leading_dash_config_works_when_pasted() -> io::Result<()> {
    let dir = TempDir::new()?;
    let root = dir.path();
    let custom = root.join("-team.yaml");
    fs::write(&custom, "# existing\n")?;

    let default_dir = root.join("xdg/agent-wrapper");
    fs::create_dir_all(&default_dir)?;
    let default = default_dir.join("config.yaml");
    let original = b"# keep the default config\n";
    fs::write(&default, original)?;

    fs::create_dir(root.join("bin"))?;
    symlink(cargo_bin!(), root.join("bin/agent-wrapper"))?;
    let in_sandbox = |program: &Path| {
        let mut command = isolated(program);
        command
            .current_dir(root)
            .env("HOME", root)
            .env("XDG_CONFIG_HOME", root.join("xdg"))
            .env("PATH", "bin");
        command
    };

    let assert = in_sandbox(cargo_bin!())
        .args(["--config=-team.yaml", "init"])
        .assert()
        .code(2);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr);
    let Some((hint, _)) = stderr
        .split_once('`')
        .and_then(|(_, rest)| rest.split_once('`'))
    else {
        panic!("expected backticked hint, got: {stderr}");
    };

    in_sandbox(Path::new("/bin/sh"))
        .args(["-c", hint])
        .assert()
        .success();

    assert_eq!(
        fs::read(&default)?,
        original,
        "the hint overwrote the default config"
    );
    assert_has_profiles(&custom);
    Ok(())
}

// macOS file systems refuse names that are not UTF-8.
#[cfg(target_os = "linux")]
#[test]
fn init_on_non_utf8_dangling_link_omits_lossy_overwrite_hint() -> io::Result<()> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let dir = TempDir::new()?;
    let link = OsString::from_vec(b"link-\xff.yaml".to_vec());
    symlink("missing.yaml", dir.path().join(&link))?;

    let assert = wrapper()
        .current_dir(dir.path())
        .arg("--config")
        .arg(link)
        .arg("init")
        .assert()
        .code(2);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr);
    assert!(stderr.contains("config already exists"), "got: {stderr}");
    assert!(
        !stderr.contains("init") && !stderr.contains("--force"),
        "dangling non-UTF-8 link must omit lossy overwrite hint, got: {stderr}"
    );
    Ok(())
}

#[test]
fn init_force_with_a_file_blocking_the_parent_folder_is_an_os_error() -> io::Result<()> {
    let dir = TempDir::new()?;
    fs::write(
        dir.path().join("blocker"),
        "a file where a folder must go\n",
    )?;

    let assert = wrapper()
        .current_dir(dir.path())
        .args(["--config", "blocker/config.yaml", "init", "--force"])
        .assert()
        .code(1);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr);
    assert!(
        !stderr.contains("--force"),
        "--force cannot fix a blocked parent folder, got: {stderr}"
    );
    assert!(
        stderr.contains("cannot write"),
        "failure should read as a write error, got: {stderr}"
    );
    Ok(())
}
