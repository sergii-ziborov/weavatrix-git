//! The merged configuration a read needs: system, user, repository, worktree.

mod include;
mod locate;
mod parse;

use std::{env, path::Path};

pub(crate) use include::Where;
pub use locate::SystemConfig;
#[cfg(feature = "write")]
pub(crate) use locate::only_git_expands;
pub(crate) use locate::{expand, path_setting, system_attributes, system_file, xdg_file};
pub(crate) use parse::parse;

use crate::Result;

#[derive(Debug, Default)]
pub(crate) struct Config {
    values: Vec<(String, Option<String>)>,
    /// Why some setting may be missing.
    incomplete: Option<String>,
    system_unknown: bool,
}

impl Config {
    pub(crate) fn load(
        system: &SystemConfig,
        common_dir: &Path,
        context: Where<'_>,
    ) -> Result<Self> {
        let mut config = Self::default();
        let (system_path, known) = system_file(system);
        config.system_unknown = !known;
        for path in system_path.into_iter().chain(locate::user_files()) {
            config.read_file(&path, context, 0)?;
        }
        config.read_file(&common_dir.join("config"), context, 0)?;
        if config.flag("extensions.worktreeconfig") == Some(true) {
            config.read_file(&context.git_dir.join("config.worktree"), context, 0)?;
        }
        config.read_environment();
        Ok(config)
    }

    fn read_environment(&mut self) {
        if env::var_os("GIT_CONFIG_PARAMETERS").is_some() {
            self.incomplete = Some("GIT_CONFIG_PARAMETERS".to_owned());
        }
        let count: usize = env::var("GIT_CONFIG_COUNT")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        for i in 0..count.min(1000) {
            if let (Ok(key), Ok(value)) = (
                env::var(format!("GIT_CONFIG_KEY_{i}")),
                env::var(format!("GIT_CONFIG_VALUE_{i}")),
            ) {
                self.values.push((lower_key(&key), Some(value)));
            }
        }
    }

    /// The last value of `key`; section and name in lower case.
    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.entry(key)
            .map(|(_, value)| value.as_deref().unwrap_or("true"))
    }

    fn entry(&self, key: &str) -> Option<&(String, Option<String>)> {
        self.values.iter().rev().find(|(name, _)| name == key)
    }

    pub(crate) fn all<'a>(&'a self, key: &'a str) -> impl Iterator<Item = &'a str> {
        self.values
            .iter()
            .filter(move |(name, _)| name == key)
            .filter_map(|(_, value)| value.as_deref())
    }

    pub(crate) fn flag(&self, key: &str) -> Option<bool> {
        match self.entry(key)?.1.as_deref() {
            None => Some(true),
            Some(value) => parse_bool(value),
        }
    }

    /// Every setting whose key starts with `prefix`, in file order.
    #[cfg(feature = "write")]
    pub(crate) fn below<'a>(&'a self, prefix: &'a str) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.values
            .iter()
            .filter(move |(name, _)| name.starts_with(prefix))
            .map(|(name, value)| (name.as_str(), value.as_deref().unwrap_or("true")))
    }

    /// Note something that decides an answer and could not be found.
    pub(crate) fn cannot_tell(&mut self, why: &str) {
        self.incomplete.get_or_insert_with(|| why.to_owned());
    }

    /// What could not be read, if anything.
    #[cfg(feature = "write")]
    pub(crate) fn missing(&self) -> Option<String> {
        self.incomplete.clone().or_else(|| {
            self.system_unknown
                .then(|| "the system config was not found".to_owned())
        })
    }

    /// Whether an absent setting may still be set somewhere we did not read.
    pub(crate) fn may_miss(&self) -> bool {
        self.system_unknown || self.incomplete.is_some()
    }
}

pub(crate) fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" => Some(true),
        "false" | "no" | "off" | "" => Some(false),
        other => {
            let digits = other.strip_suffix(['k', 'm', 'g']).unwrap_or(other);
            digits.parse::<i64>().ok().map(|number| number != 0)
        }
    }
}

fn lower_key(key: &str) -> String {
    match (key.find('.'), key.rfind('.')) {
        (Some(first), Some(last)) if first < last => format!(
            "{}{}{}",
            key[..first].to_ascii_lowercase(),
            &key[first..last],
            key[last..].to_ascii_lowercase()
        ),
        _ => key.to_ascii_lowercase(),
    }
}
