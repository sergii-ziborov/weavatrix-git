//! Everything that turns a work file into what git would store: settings,
//! attributes, ignore rules. Loaded afresh for each read.

use std::{
    borrow::Cow,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    GitError, Index, ObjectId, Repository, Result, Undecided,
    attributes::{Attributes, Value},
    config::{self, Config, SystemConfig, Where},
    eol::{self, Action},
    ignore::{self, Chain, Rules},
};

/// How one path's content is stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Conversion {
    Known(Action),
    /// A setting that decides the line ends could not be read.
    Unknown,
    Blocked(Undecided),
}

#[allow(clippy::struct_excessive_bools)] // one per git setting
pub(crate) struct WorkRules<'a> {
    pub repo: &'a Repository,
    pub root: PathBuf,
    pub config: Config,
    pub attributes: Attributes<'a>,
    pub ignore_base: Chain,
    pub ignore_case: bool,
    pub file_mode: bool,
    pub symlinks: bool,
    pub trust_ctime: bool,
    pub minimal_stat: bool,
    autocrlf: Option<bool>,
}

/// The index content of a path, for a work file that is not there.
pub(crate) fn index_copy<'a>(
    repo: &'a Repository,
    index: &'a Index,
) -> impl Fn(&[u8]) -> Option<Vec<u8>> + Sync + 'a {
    |path| {
        let entry = index.entries().get(index.lower_bound(path))?;
        if entry.path != path {
            return None;
        }
        repo.object_shared(entry.id)
            .ok()
            .map(|object| object.data.clone())
    }
}

impl<'a> WorkRules<'a> {
    pub(crate) fn load(
        repo: &'a Repository,
        copy: crate::attributes::IndexCopy<'a>,
    ) -> Result<Self> {
        let root = repo
            .work_dir()
            .ok_or_else(|| GitError::Unsupported("work tree read in a bare repository".to_owned()))?
            .to_owned();
        let head = repo.head()?;
        let branch = head
            .symbolic
            .as_deref()
            .and_then(|name| name.strip_prefix("refs/heads/"));
        let context = Where {
            git_dir: repo.git_dir(),
            branch,
        };
        let config = Config::load(&repo.system_config, repo.common_dir(), context)?;
        let flag = |key: &str, fallback: bool| config.flag(key).unwrap_or(fallback);
        let ignore_case = flag("core.ignorecase", false);
        let autocrlf = match config.get("core.autocrlf") {
            Some(value) if value.eq_ignore_ascii_case("input") => Some(true),
            Some(value) => config::parse_bool(value),
            None => (!config.may_miss()).then_some(false),
        };
        let attributes = Attributes::load(
            &root,
            repo.common_dir(),
            &attribute_files(repo, &config),
            ignore_case,
            copy,
        );
        Ok(Self {
            repo,
            ignore_base: ignore_base(repo, &config),
            ignore_case,
            file_mode: flag("core.filemode", !cfg!(windows)),
            symlinks: flag("core.symlinks", !cfg!(windows)),
            trust_ctime: flag("core.trustctime", true),
            minimal_stat: config
                .get("core.checkstat")
                .is_some_and(|v| v.eq_ignore_ascii_case("minimal")),
            autocrlf,
            attributes,
            config,
            root,
        })
    }

    pub(crate) fn conversion(&self, path: &[u8]) -> Conversion {
        let found = self.attributes.of(path);
        if let Value::Text(name) = found.get("filter") {
            let runs = ["clean", "process"].iter().any(|step| {
                let key = format!("filter.{name}.{step}");
                self.config.get(&key).is_some_and(|v| !v.is_empty())
            });
            if runs {
                return Conversion::Blocked(Undecided::Filter(name.clone()));
            }
        }
        if *found.get("ident") == Value::Set {
            return Conversion::Blocked(Undecided::Ident);
        }
        if let Value::Text(name) = found.get("working-tree-encoding")
            && !name.eq_ignore_ascii_case("utf-8")
        {
            return Conversion::Blocked(Undecided::Encoding(name.clone()));
        }
        eol::action(&found, self.autocrlf).map_or(Conversion::Unknown, Conversion::Known)
    }

    /// The bytes git would store for `data`, given what the index has now.
    pub(crate) fn stored<'d>(
        &self,
        data: &'d [u8],
        conversion: &Conversion,
        index_id: Option<ObjectId>,
    ) -> std::result::Result<Cow<'d, [u8]>, Undecided> {
        let index_has_crlf = || match index_id {
            None => Ok(false),
            Some(id) => match self.repo.object_shared(id) {
                Ok(object) => Ok(eol::text_with_crlf(&object.data)),
                Err(_) => Err(Undecided::MissingObject),
            },
        };
        match conversion {
            Conversion::Blocked(why) => Err(why.clone()),
            Conversion::Known(action) => eol::to_stored(data, *action, index_has_crlf),
            Conversion::Unknown => {
                let converted = eol::to_stored(data, Action::Auto, index_has_crlf)?;
                if converted.len() == data.len() {
                    Ok(converted)
                } else {
                    Err(Undecided::ConfigUnknown)
                }
            }
        }
    }
}

fn attribute_files(repo: &Repository, config: &Config) -> Vec<PathBuf> {
    let system = match &repo.system_config {
        SystemConfig::None => None,
        other => config::system_file(other)
            .0
            .and_then(|path| path.parent().map(|dir| dir.join("gitattributes"))),
    };
    let user = config
        .get("core.attributesfile")
        .map(config::expand)
        .or_else(|| config::xdg_file("attributes"));
    system.into_iter().chain(user).collect()
}

/// The user's ignore file, with `info/exclude` above it.
fn ignore_base(repo: &Repository, config: &Config) -> Chain {
    let user = config
        .get("core.excludesfile")
        .map(config::expand)
        .or_else(|| config::xdg_file("ignore"));
    let info = repo.common_dir().join("info").join("exclude");
    let mut chain = None;
    for path in user.iter().map(PathBuf::as_path).chain([Path::new(&info)]) {
        if let Ok(data) = fs::read(path) {
            chain = ignore::push(&chain, Rules::parse(b"", &data));
        }
    }
    chain
}
