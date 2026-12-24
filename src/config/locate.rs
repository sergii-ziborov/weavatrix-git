//! Where git's system and user files are, without starting git.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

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
