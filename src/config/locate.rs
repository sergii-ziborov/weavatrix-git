//! Where git's system and user files are, without starting git.

use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

use super::Config;

/// Which system-level configuration the engine reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SystemConfig {
    /// The environment, else a search from the `git` found in `PATH`.
    #[default]
    Detect,
    /// This file, as `git var GIT_CONFIG_SYSTEM` prints it.
    File(PathBuf),
    /// No system configuration at all.
    None,
}

/// The system file and whether its content is known. `(None, true)` means
/// there is none; `(None, false)` means it could not be found.
pub(crate) fn system_file(system: &SystemConfig) -> (Option<PathBuf>, bool) {
    match system {
        SystemConfig::None => (None, true),
        SystemConfig::File(path) => {
            let found = path.is_file();
            (found.then(|| path.clone()), found)
        }
        SystemConfig::Detect => detect(),
    }
}

fn detect() -> (Option<PathBuf>, bool) {
    if env::var("GIT_CONFIG_NOSYSTEM").is_ok_and(|v| super::parse_bool(&v) == Some(true)) {
        return (None, true);
    }
    if let Some(path) = env::var_os("GIT_CONFIG_SYSTEM").map(PathBuf::from) {
        return (path.is_file().then_some(path), true);
    }
    if !cfg!(windows) {
        let path = PathBuf::from("/etc/gitconfig");
        return (path.is_file().then_some(path), true);
    }
    let found = install_dirs()
        .into_iter()
        .flat_map(|bin| {
            [
                bin.join("../etc/gitconfig"),
                bin.join("../../etc/gitconfig"),
            ]
        })
        .find(|path| path.is_file());
    let known = found.is_some();
    (found, known)
}

/// Folders holding the real `git.exe`, following a scoop shim.
fn install_dirs() -> Vec<PathBuf> {
    let Some(paths) = env::var_os("PATH") else {
        return Vec::new();
    };
    let name = if cfg!(windows) { "git.exe" } else { "git" };
    let Some(directory) = env::split_paths(&paths).find(|dir| dir.join(name).is_file()) else {
        return Vec::new();
    };
    let shim = fs::read_to_string(directory.join("git.shim"))
        .ok()
        .and_then(|text| shim_target(&text));
    let real = shim.as_deref().and_then(Path::parent);
    vec![real.map_or(directory.clone(), Path::to_owned)]
}

fn shim_target(text: &str) -> Option<PathBuf> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "path").then(|| PathBuf::from(value.trim().trim_matches('"')))
    })
}

pub(crate) fn home() -> Option<PathBuf> {
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        return Some(PathBuf::from(home));
    }
    if cfg!(windows)
        && let (Some(drive), Some(path)) = (env::var_os("HOMEDRIVE"), env::var_os("HOMEPATH"))
    {
        let mut joined = drive;
        joined.push(path);
        let joined = PathBuf::from(joined);
        if joined.is_dir() {
            return Some(joined);
        }
    }
    env::var_os("USERPROFILE").map(PathBuf::from)
}

/// `$XDG_CONFIG_HOME/git/<name>`, else `~/.config/git/<name>`.
pub(crate) fn xdg_file(name: &str) -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".config")))
        .map(|base| base.join("git").join(name))
}

/// A form of a path that only git can expand: `%(prefix)/`, `~user/`.
pub(crate) fn only_git_expands(value: &str) -> bool {
    value.starts_with("%(") || (value.starts_with('~') && !value.starts_with("~/"))
}

/// A path setting as git reads it. `:(optional)` before a file that is not
/// there leaves the key unset, whatever an earlier line said.
pub(crate) fn path_setting<'a>(config: &'a Config, key: &str, root: &Path) -> Option<&'a str> {
    let value = config.get(key)?;
    let Some(rest) = value.strip_prefix(":(optional)") else {
        return Some(value);
    };
    // Whether such a file is there is git's to say as well.
    if only_git_expands(rest) {
        return Some(rest);
    }
    let missing = || {
        let found = fs::metadata(root.join(expand(rest)));
        found.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
    };
    (!rest.is_empty() && !missing()).then_some(rest)
}

/// git's system attributes file belongs to the installation. What names the
/// system config, `GIT_CONFIG_SYSTEM` included, does not move it. `(None, true)`
/// means there is none; `(None, false)` that the installation was not found.
pub(crate) fn system_attributes(system: &SystemConfig) -> (Option<PathBuf>, bool) {
    if *system == SystemConfig::None {
        return (None, true);
    }
    let bin = install_dirs().into_iter().next();
    let (etc, known) = if cfg!(windows) {
        let Some(bin) = bin else {
            return (None, false);
        };
        // `cmd` and `bin` sit in the top folder, `mingw64/bin` one below it.
        let above = bin.parent().unwrap_or(&bin);
        let nested = above.file_name().is_some_and(|name| {
            let name = name.to_string_lossy().to_ascii_lowercase();
            ["mingw64", "mingw32", "clangarm64", "usr"].contains(&name.as_str())
        });
        let top = if nested {
            above.parent().unwrap_or(above)
        } else {
            above
        };
        let etc = top.join("etc");
        let known = etc.is_dir();
        (etc, known)
    } else {
        // git built for `/usr` reads `/etc`, any other one `<prefix>/etc`.
        let own = bin.filter(|bin| bin != Path::new("/usr/bin") && bin != Path::new("/bin"));
        let prefix = own.as_deref().and_then(Path::parent);
        let etc = prefix.map_or_else(|| PathBuf::from("/etc"), |prefix| prefix.join("etc"));
        (etc, true)
    };
    let file = etc.join("gitattributes");
    (file.is_file().then_some(file), known)
}

/// A config path value, with `~/` expanded.
pub(crate) fn expand(value: &str) -> PathBuf {
    match (value.strip_prefix("~/"), home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(value),
    }
}

/// User files, lowest first.
pub(crate) fn user_files() -> Vec<PathBuf> {
    if let Some(path) = env::var_os("GIT_CONFIG_GLOBAL") {
        return vec![PathBuf::from(path)];
    }
    xdg_file("config")
        .into_iter()
        .chain(home().map(|home| home.join(".gitconfig")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_attributes_are_looked_for_where_git_looks() {
        let output = std::process::Command::new("git")
            .args(["var", "GIT_ATTR_SYSTEM"])
            .output()
            .unwrap();
        let gits = PathBuf::from(String::from_utf8(output.stdout).unwrap().trim());
        // Where the system config is said to be makes no difference.
        let elsewhere = SystemConfig::File("elsewhere/gitconfig".into());
        for system in [SystemConfig::Detect, elsewhere] {
            let (found, known) = system_attributes(&system);
            assert!(known, "{system:?}");
            let real = |path: &Path| path.canonicalize().unwrap();
            let expected = gits.is_file().then(|| real(&gits));
            assert_eq!(found.map(|path| real(&path)), expected, "{system:?}");
        }
        assert_eq!(system_attributes(&SystemConfig::None), (None, true));
    }
}
