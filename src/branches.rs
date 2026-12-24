//! Local and remote-tracking branches with their upstreams.

use std::{collections::BTreeMap, fs, path::Path};

use crate::{
    Commit, GitError, ObjectId, Repository, Result, Tracking,
    config::{Config, Where},
    refs,
};

#[derive(Clone, Copy, Debug)]
pub struct BranchOptions {
    pub local: bool,
    pub remote: bool,
    /// Count ahead and behind for branches with an upstream.
    pub tracking: bool,
    /// Commits to visit for one count before giving `TooFar`.
    pub max_walk: usize,
}

impl Default for BranchOptions {
    fn default() -> Self {
        Self {
            local: true,
            remote: true,
            tracking: true,
            max_walk: 100_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BranchKind {
    Local,
    Remote,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Upstream {
    /// Full ref name.
    pub name: String,
    pub tracking: Tracking,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// Full ref name, as `git for-each-ref` prints it.
    pub name: String,
    /// Without `refs/heads/` or `refs/remotes/`.
    pub short: String,
    pub kind: BranchKind,
    /// HEAD is on this branch.
    pub current: bool,
    pub target: ObjectId,
    /// `None` without an upstream, or when `tracking` was not asked for.
    pub upstream: Option<Upstream>,
    pub last: Commit,
}

const HEADS: &str = "refs/heads/";
const REMOTES: &str = "refs/remotes/";

impl Repository {
    /// Branches in ref-name order.
    pub fn branches(&self, options: &BranchOptions) -> Result<Vec<Branch>> {
        let all = self.branch_refs()?;
        let head = self.head()?.symbolic;
        let context = Where {
            git_dir: self.git_dir(),
            branch: head.as_deref().and_then(|name| name.strip_prefix(HEADS)),
        };
        let config = Config::load(&self.system_config, self.common_dir(), context)?;
        let mut branches = Vec::new();
        for (name, target) in &all {
            let (kind, short) = match name.strip_prefix(HEADS) {
                Some(short) => (BranchKind::Local, short),
                None => (BranchKind::Remote, &name[REMOTES.len()..]),
            };
            let wanted = match kind {
                BranchKind::Local => options.local,
                BranchKind::Remote => options.remote,
            };
            if !wanted {
                continue;
            }
            let upstream = (kind == BranchKind::Local && options.tracking)
                .then(|| upstream_name(&config, short))
                .flatten();
            let upstream = upstream
                .map(|upstream| {
                    let theirs = match all.get(&upstream) {
                        Some(id) => Some(*id),
                        None => self.reference(&upstream).ok().map(|r| r.target),
                    };
                    let tracking = match theirs {
                        Some(theirs) => self.ahead_behind(*target, theirs, options.max_walk)?,
                        None => Tracking::Gone,
                    };
                    Ok::<_, GitError>(Upstream {
                        name: upstream,
                        tracking,
                    })
                })
                .transpose()?;
            branches.push(Branch {
                name: name.clone(),
                short: short.to_owned(),
                kind,
                current: head.as_deref() == Some(name),
                target: *target,
                upstream,
                last: self.commit(*target)?,
            });
        }
        Ok(branches)
    }

    /// Branch refs, packed and loose (loose wins).
    fn branch_refs(&self) -> Result<BTreeMap<String, ObjectId>> {
        let mut all = BTreeMap::new();
        if let Some(packed) = refs::read_text(&self.common_dir().join("packed-refs"))? {
            for line in packed.lines() {
                if let Some((hex, name)) = line.split_once(' ')
                    && (name.starts_with(HEADS) || name.starts_with(REMOTES))
                {
                    all.insert(
                        name.to_owned(),
                        ObjectId::from_hex_for(hex, self.hash_kind())?,
                    );
                }
            }
        }
        for root in [HEADS, REMOTES] {
            let mut names = Vec::new();
            loose_names(self.common_dir(), root, 0, &mut names)?;
            for name in names {
                // A broken or dangling symbolic ref is not listed, as in git.
                if let Ok(reference) = self.reference(&name) {
                    all.insert(name, reference.target);
                }
            }
        }
        Ok(all)
    }
}

fn loose_names(common: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) -> Result<()> {
    let entries = match fs::read_dir(common.join(prefix)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        let Some(part) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let name = format!("{prefix}{part}");
        if entry.file_type()?.is_dir() {
            if depth < 32 {
                loose_names(common, &format!("{name}/"), depth + 1, out)?;
            }
        } else if refs::validate_name(&name).is_ok() {
            out.push(name);
        }
    }
    Ok(())
}

/// Where `git` tracks a branch: `branch.<name>.merge` seen through the
/// remote's fetch refspecs.
fn upstream_name(config: &Config, short: &str) -> Option<String> {
    let remote = config.get(&format!("branch.{short}.remote"))?;
    let merge = config.get(&format!("branch.{short}.merge"))?;
    if remote == "." {
        return Some(merge.to_owned());
    }
    let key = format!("remote.{remote}.fetch");
    config.all(&key).find_map(|spec| mapped(spec, merge))
}

fn mapped(spec: &str, name: &str) -> Option<String> {
    let (source, target) = spec.trim_start_matches('+').split_once(':')?;
    let target = match source.split_once('*') {
        Some((head, tail)) => {
            let middle = name.strip_prefix(head)?.strip_suffix(tail)?;
            target.replacen('*', middle, 1)
        }
        None if source == name => target.to_owned(),
        None => return None,
    };
    Some(target)
}
