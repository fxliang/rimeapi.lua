//! Paths crossing into Lua/librime must work with Lua templates, glog and LevelDB.
//! Keep Rust's canonical paths in the workspace; convert only at the child boundary.
use anyhow::Result;
use std::{
    path::{Path, PathBuf},
    process::Command,
};

pub fn child_path(path: &Path) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        use std::{
            ffi::OsString,
            path::{Component, Prefix},
        };
        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            let mut plain = match prefix.kind() {
                Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:\\", char::from(drive))),
                Prefix::VerbatimUNC(server, share) => {
                    let mut root = OsString::from(r"\\");
                    root.push(server);
                    root.push(r"\");
                    root.push(share);
                    root.push(r"\");
                    PathBuf::from(root)
                }
                Prefix::Verbatim(_) | Prefix::DeviceNS(_) => {
                    anyhow::bail!(
                        "Lua/librime cannot use this Windows device path: {}",
                        path.display()
                    );
                }
                _ => return Ok(path.to_owned()),
            };
            // The root is already present; pushing RootDir would discard UNC/drive parts.
            for component in components {
                if component != Component::RootDir {
                    plain.push(component.as_os_str());
                }
            }
            return Ok(plain);
        }
    }
    Ok(path.to_owned())
}

pub fn command(lua: &Path, runtime: &Path, cwd: &Path) -> Result<Command> {
    let mut command = Command::new(child_path(lua)?);
    command.current_dir(child_path(cwd)?);
    // Unix loaders do not necessarily search the interpreter's directory.
    for var in ["LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "PATH"] {
        let mut paths = vec![child_path(runtime)?];
        if let Some(old) = std::env::var_os(var) {
            paths.extend(std::env::split_paths(&old));
        }
        command.env(var, std::env::join_paths(paths)?);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    Ok(command)
}

pub fn pty_command(lua: &Path, runtime: &Path, cwd: &Path) -> Result<portable_pty::CommandBuilder> {
    let base = command(lua, runtime, cwd)?;
    let mut command = portable_pty::CommandBuilder::new(base.get_program());
    command.cwd(base.get_current_dir().expect("child working directory"));
    // CommandBuilder also reads the Windows registry. Use the assistant's actual
    // environment, then apply the same loader paths as the noninteractive runner.
    command.env_clear();
    for (key, value) in std::env::vars_os() {
        command.env(key, value);
    }
    for (key, value) in base.get_envs() {
        if let Some(value) = value {
            command.env(key, value);
        }
    }
    command.env("TERM", "xterm-256color");
    Ok(command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_paths_are_preserved() {
        for value in [
            "relative path",
            "/tmp/rime 中文",
            r"E:\Rime data",
            r"\\server\share\Rime",
        ] {
            assert_eq!(child_path(Path::new(value)).unwrap(), Path::new(value));
        }
    }

    #[cfg(windows)]
    #[test]
    fn child_paths_convert_drive_and_unc_without_losing_unicode() {
        for (input, expected) in [
            (
                r"\\?\E:\Rime 中文\runs\try-123\log",
                r"E:\Rime 中文\runs\try-123\log",
            ),
            (r"\\?\E:\", r"E:\"),
            (r"\\?\UNC\服务器\共享\目录", r"\\服务器\共享\目录"),
            (r"\\?\UNC\server\share\", r"\\server\share\"),
        ] {
            assert_eq!(
                child_path(Path::new(input)).unwrap().as_os_str(),
                Path::new(expected).as_os_str()
            );
        }
        for input in [r"\\?\GLOBALROOT\Device\HarddiskVolume1", r"\\.\pipe\rime"] {
            assert!(child_path(Path::new(input)).is_err());
        }
    }
}
