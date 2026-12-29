use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::{fs, io};

pub fn write_executable(dir: &Path, name: &str, contents: &str) -> io::Result<()> {
    let path = dir.join(name);
    fs::write(&path, contents)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}
