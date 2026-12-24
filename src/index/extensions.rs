//! Index extensions. Only the cache tree is read; unknown mandatory ones stop.

use super::entry::read_u32;
use crate::{GitError, HashKind, ObjectId, Result, error::invalid};

/// A node of the `TREE` extension: the tree git last wrote for one folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CacheTree {
    pub name: Vec<u8>,
    /// `None` when the folder changed since the tree was written.
    pub id: Option<ObjectId>,
    pub children: Vec<CacheTree>,
}

impl CacheTree {
    pub(crate) fn child(&self, name: &[u8]) -> Option<&Self> {
        self.children.iter().find(|child| child.name == name)
    }
}

pub(super) fn parse(
    data: &[u8],
    mut cursor: usize,
    end: usize,
    hash: HashKind,
) -> Result<Option<CacheTree>> {
    let mut tree = None;
    while cursor < end {
        if cursor.saturating_add(8) > end {
            return Err(invalid("truncated index extension"));
        }
        let signature = &data[cursor..cursor + 4];
        let length = usize::try_from(read_u32(data, cursor + 4)?)
            .map_err(|_| invalid("index extension length overflow"))?;
        if signature[0].is_ascii_lowercase() {
            return Err(GitError::Unsupported(format!(
                "mandatory index extension {}",
                String::from_utf8_lossy(signature)
            )));
        }
        let next = cursor
            .checked_add(8 + length)
            .filter(|next| *next <= end)
            .ok_or_else(|| invalid("index extension is out of bounds"))?;
        if signature == b"TREE" {
            // A broken cache only costs speed, so it is dropped, not an error.
            tree = tree_cache(&data[cursor + 8..next], hash);
        }
        cursor = next;
    }
    Ok(tree)
}

pub(super) fn tree_cache(mut data: &[u8], hash: HashKind) -> Option<CacheTree> {
    node(&mut data, hash, 0)
}

fn node(data: &mut &[u8], hash: HashKind, depth: usize) -> Option<CacheTree> {
    if depth > 256 {
        return None;
    }
    let name = until(data, 0)?.to_vec();
    let count: i64 = std::str::from_utf8(until(data, b' ')?).ok()?.parse().ok()?;
    let children: usize = std::str::from_utf8(until(data, b'\n')?)
        .ok()?
        .parse()
        .ok()?;
    let mut id = None;
    if count >= 0 {
        let (bytes, rest) = data.split_at_checked(hash.bytes())?;
        id = ObjectId::from_bytes(bytes).ok();
        *data = rest;
    }
    let children = (0..children)
        .map(|_| node(data, hash, depth + 1))
        .collect::<Option<Vec<_>>>()?;
    Some(CacheTree { name, id, children })
}

fn until<'a>(data: &mut &'a [u8], stop: u8) -> Option<&'a [u8]> {
    let at = data.iter().position(|byte| *byte == stop)?;
    let (head, rest) = data.split_at(at);
    *data = &rest[1..];
    Some(head)
}
