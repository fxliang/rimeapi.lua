use mlua::{Lua, Result, Table};
use std::{fs, io, path::Path};

pub fn register(lua: &Lua, module: &Table) -> Result<()> {
    module.set(
        "current_dir",
        lua.create_function(|_, ()| {
            let path = std::env::current_dir().map_err(mlua::Error::external)?;
            path.into_os_string()
                .into_string()
                .map_err(|_| mlua::Error::external("current directory is not valid UTF-8"))
        })?,
    )?;
    module.set(
        "mkdir",
        lua.create_function(|_, path: String| {
            fs::create_dir_all(super::expand_path(path)).map_err(mlua::Error::external)?;
            Ok(true)
        })?,
    )?;
    module.set(
        "tempdir",
        lua.create_function(|_, prefix: Option<String>| {
            let prefix = prefix.unwrap_or_else(|| "rimeplum-".into());
            if prefix.contains(['/', '\\']) || prefix.contains('\0') {
                return Err(mlua::Error::external(
                    "tempdir prefix must not contain path separators",
                ));
            }
            let dir = tempfile::Builder::new()
                .prefix(&prefix)
                .tempdir()
                .map_err(mlua::Error::external)?;
            let path = dir
                .path()
                .to_str()
                .ok_or_else(|| mlua::Error::external("temporary directory is not valid UTF-8"))?
                .to_owned();
            // Lua receives a path, so GC and scope exit must not remove its directory.
            let _ = dir.keep();
            Ok(path)
        })?,
    )?;
    module.set(
        "remove",
        lua.create_function(|_, (path, recursive): (String, Option<bool>)| {
            if path.trim().is_empty() {
                return Err(mlua::Error::external("refusing to remove an empty path"));
            }
            let path = super::expand_path(path);
            let metadata = match fs::symlink_metadata(&path) {
                Ok(metadata) => metadata,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
                Err(error) => return Err(mlua::Error::external(error)),
            };
            if metadata.is_dir() {
                let absolute = fs::canonicalize(&path).map_err(mlua::Error::external)?;
                let cwd = std::env::current_dir().map_err(mlua::Error::external)?;
                if absolute.parent().is_none() || cwd.starts_with(&absolute) {
                    return Err(mlua::Error::external(
                        "refusing to remove the root, current directory, or its ancestors",
                    ));
                }
                if recursive.unwrap_or(false) {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_dir(&path)
                }
            } else {
                remove_file_or_link(&path)
            }
            .map_err(mlua::Error::external)?;
            Ok(true)
        })?,
    )?;
    Ok(())
}

fn remove_file_or_link(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if fs::symlink_metadata(path)?.file_type().is_symlink_dir() {
            return fs::remove_dir(path);
        }
    }
    fs::remove_file(path)
}
