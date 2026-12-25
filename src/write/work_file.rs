//! One work file, read so that its content and its stat data belong together.

use std::{
    fs::{self, File, Metadata},
    io::{self, Read},
    path::Path,
    time::Duration,
};

use super::reason::{Outcome, Reason, WriteError};
use crate::{
    ObjectId, Undecided,
    attributes::Value,
    eol::{self, Action},
    index::EntryStat,
    status::stat::{self, Kind, Stat},
    work_rules::{Conversion, WorkRules},
};

/// Larger files are git's: it streams them.
const MAX_BYTES: u64 = 512 * 1024 * 1024;

/// What the index and HEAD hold for the path now.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Held {
    pub index: Option<(u32, ObjectId)>,
    pub head: Option<(u32, ObjectId)>,
    /// `head` was looked up: a commit of paths is being made.
    pub commit: bool,
}

impl Held {
    fn mode(self) -> Option<u32> {
        self.index.or(self.head).map(|(mode, _)| mode)
    }
}

pub(super) struct WorkFile {
    pub mode: u32,
    /// As git would store it.
    pub data: Vec<u8>,
    pub stat: Stat,
    pub owner: [u32; 4],
    pub warning: Option<String>,
}

pub(super) enum Seen {
    Gone,
    Folder,
    File(WorkFile),
}

impl WorkFile {
    pub(super) const fn nanos(&self) -> EntryStat {
        EntryStat {
            ctime_nanos: self.stat.ctime.1,
            mtime_nanos: self.stat.mtime.1,
        }
    }
}

pub(super) fn full_path(rules: &WorkRules<'_>, path: &[u8]) -> std::path::PathBuf {
    rules.root.join(String::from_utf8_lossy(path).as_ref())
}

/// `path` has passed `names::check`.
pub(super) fn read(rules: &WorkRules<'_>, path: &[u8], held: Held) -> Outcome<Seen> {
    let full = full_path(rules, path);
    let metadata = match fs::symlink_metadata(&full) {
        Ok(metadata) => metadata,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(Seen::Gone);
        }
        Err(error) => return Err(error.into()),
    };
    let stat = stat::of(&metadata, || full.clone());
    match stat.kind {
        Kind::Folder => Ok(Seen::Folder),
        Kind::Link => link(path, &full, stat, &metadata),
        Kind::File if !metadata.is_file() => Err(Reason::UnsafeName(path.to_vec()).into()),
        Kind::File => {
            let limit = MAX_BYTES.min(rules.repo.limits().max_object_bytes as u64);
            let (data, metadata) = steady(path, &full, limit)?;
            let stat = stat::of(&metadata, || full.clone());
            let mode = mode(rules, stat, held);
            let (data, warning) = convert(rules, path, data, mode, held)?;
            Ok(Seen::File(WorkFile {
                mode,
                data,
                stat,
                owner: owner(&metadata),
                warning,
            }))
        }
    }
}

fn link(path: &[u8], full: &Path, stat: Stat, metadata: &Metadata) -> Outcome<Seen> {
    let data = stat::link_target(full)?;
    if String::from_utf8_lossy(&data).contains('\u{fffd}') {
        return Err(Reason::UnsafeName(path.to_vec()).into());
    }
    Ok(Seen::File(WorkFile {
        mode: 0o120_000,
        data,
        // Size 0 makes every later status compare the target itself.
        stat: Stat { len: 0, ..stat },
        owner: owner(metadata),
        warning: None,
    }))
}

/// Content that did not change between two looks at the file.
fn steady(path: &[u8], full: &Path, limit: u64) -> Outcome<(Vec<u8>, Metadata)> {
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(15));
        }
        let mut file = File::open(full)?;
        let before = file.metadata()?;
        if before.len() > limit {
            return Err(Reason::TooLarge(path.to_vec()).into());
        }
        let mut data = Vec::with_capacity(usize::try_from(before.len()).unwrap_or(0) + 1);
        // One byte more than allowed shows a file that grows.
        (&mut file).take(before.len() + 1).read_to_end(&mut data)?;
        let after = file.metadata()?;
        // By name as well: an editor may have put a new file there.
        let named = fs::symlink_metadata(full)?;
        let marks = |of: &Metadata| {
            let stat = stat::of(of, || full.to_owned());
            (stat.kind, stat.len, stat.mtime, stat.ctime, owner(of))
        };
        let same = [&after, &named]
            .iter()
            .all(|now| marks(now) == marks(&before));
        if same && data.len() as u64 == before.len() {
            return Ok((data, before));
        }
    }
    Err(WriteError::Stale(path.to_vec()))
}

fn mode(rules: &WorkRules<'_>, stat: Stat, held: Held) -> u32 {
    let held = held.mode();
    if !rules.symlinks && held == Some(0o120_000) {
        return 0o120_000;
    }
    if !rules.file_mode {
        return held
            .filter(|mode| mode & 0o170_000 == 0o100_000)
            .unwrap_or(0o100_644);
    }
    if stat.executable {
        0o100_755
    } else {
        0o100_644
    }
}

#[cfg(unix)]
fn owner(metadata: &Metadata) -> [u32; 4] {
    use std::os::unix::fs::MetadataExt;
    #[allow(clippy::cast_possible_truncation)] // the index keeps 32 bits
    [
        metadata.dev() as u32,
        metadata.ino() as u32,
        metadata.uid(),
        metadata.gid(),
    ]
}

#[cfg(not(unix))]
const fn owner(_: &Metadata) -> [u32; 4] {
    [0; 4]
}

#[allow(clippy::similar_names)] // held by the index, and HEAD
/// git's work-file-to-blob conversion, or the reason to leave it to git.
fn convert(
    rules: &WorkRules<'_>,
    path: &[u8],
    data: Vec<u8>,
    mode: u32,
    held: Held,
) -> Outcome<(Vec<u8>, Option<String>)> {
    let found = rules.attributes.of(path);
    if let Value::Text(name) = found.get("filter") {
        let required = format!("filter.{name}.required");
        if rules.config.flag(&required) == Some(true) {
            return Err(Reason::CleanFilter(path.to_vec()).into());
        }
    }
    let conversion = rules.conversion(path);
    let undecided = |why: Undecided| WriteError::from(Reason::undecided(path, &why));
    // A link kept as a plain file. git converts it like any file: its filter
    // and `ident` run, and so would the line ends.
    if mode == 0o120_000 {
        if let Conversion::Blocked(why) = conversion {
            return Err(undecided(why));
        }
        if data.contains(&b'\r') {
            return Err(Reason::SafeCrlf(path.to_vec()).into());
        }
        return Ok((data, None));
    }
    let index = held.index.map(|(_, id)| id);
    let stored = rules
        .stored(&data, &conversion, index)
        .map_err(undecided)?
        .into_owned();
    // `git commit -- path` asks HEAD's blob, `git add` the staged one, whether
    // CR LF is kept. Where the two disagree, git shall decide.
    let head = held.head.map(|(_, id)| id);
    if held.commit && head != index && conversion == Conversion::Known(Action::Auto) {
        let other = rules.stored(&data, &conversion, head).map_err(undecided)?;
        if *other != *stored {
            return Err(Reason::SafeCrlf(path.to_vec()).into());
        }
    }
    let name = || String::from_utf8_lossy(path);
    let changed = stored.len() != data.len();
    if conversion != Conversion::Known(Action::Keep)
        && refuses_loss(rules, &found.get("eol").clone(), &data)
    {
        return Err(Reason::SafeCrlf(path.to_vec()).into());
    }
    let warning = changed.then(|| format!("CR LF is stored as LF in {}", name()));
    Ok((stored, warning))
}

/// `core.safecrlf = true`: line ends must come back the same on checkout.
fn refuses_loss(rules: &WorkRules<'_>, eol: &Value, data: &[u8]) -> bool {
    let config = &rules.config;
    let Some(value) = config.get("core.safecrlf") else {
        return false;
    };
    if value.eq_ignore_ascii_case("warn") || config.flag("core.safecrlf") == Some(false) {
        return false;
    }
    let input = config
        .get("core.autocrlf")
        .is_some_and(|value| value.eq_ignore_ascii_case("input"));
    let stays_lf = input && !matches!(eol, Value::Text(text) if text == "crlf");
    eol::has_crlf(data) || (data.contains(&b'\n') && !stays_lf)
}
