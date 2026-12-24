//! SHA-1 and SHA-256 over byte streams, for hashing work-tree content.

mod sha1;
mod sha256;

use crate::{HashKind, ObjectId};

pub(crate) enum Hasher {
    Sha1(Blocks<5>),
    Sha256(Blocks<8>),
}

/// Buffered 64-byte block state shared by both functions.
pub(crate) struct Blocks<const N: usize> {
    state: [u32; N],
    buffer: [u8; 64],
    used: usize,
    total: u64,
}

impl<const N: usize> Blocks<N> {
    const fn new(state: [u32; N]) -> Self {
        Self {
            state,
            buffer: [0; 64],
            used: 0,
            total: 0,
        }
    }

    fn update(&mut self, mut data: &[u8], compress: fn(&mut [u32; N], &[u8; 64])) {
        self.total = self.total.wrapping_add(data.len() as u64);
        if self.used > 0 {
            let take = (64 - self.used).min(data.len());
            self.buffer[self.used..self.used + take].copy_from_slice(&data[..take]);
            self.used += take;
            data = &data[take..];
            if self.used < 64 {
                return;
            }
            compress(&mut self.state, &self.buffer);
            self.used = 0;
        }
        let mut chunks = data.chunks_exact(64);
        for chunk in &mut chunks {
            compress(&mut self.state, chunk.try_into().expect("64 bytes"));
        }
        let rest = chunks.remainder();
        self.buffer[..rest.len()].copy_from_slice(rest);
        self.used = rest.len();
    }

    fn finish(mut self, compress: fn(&mut [u32; N], &[u8; 64])) -> [u8; 32] {
        let bits = self.total.wrapping_mul(8);
        let padding = [0_u8; 64];
        self.update(&[0x80], compress);
        let zeros = (120 - self.used) % 64;
        self.update(&padding[..zeros], compress);
        self.update(&bits.to_be_bytes(), compress);
        let mut output = [0_u8; 32];
        for (slot, word) in output.chunks_exact_mut(4).zip(self.state) {
            slot.copy_from_slice(&word.to_be_bytes());
        }
        output
    }
}

impl Hasher {
    pub(crate) fn new(kind: HashKind) -> Self {
        match kind {
            HashKind::Sha1 => Self::Sha1(Blocks::new(sha1::INITIAL)),
            HashKind::Sha256 => Self::Sha256(Blocks::new(sha256::INITIAL)),
        }
    }

    pub(crate) fn update(&mut self, data: &[u8]) {
        match self {
            Self::Sha1(blocks) => blocks.update(data, sha1::compress),
            Self::Sha256(blocks) => blocks.update(data, sha256::compress),
        }
    }

    pub(crate) fn finish(self) -> ObjectId {
        let (bytes, length) = match self {
            Self::Sha1(blocks) => (blocks.finish(sha1::compress), 20),
            Self::Sha256(blocks) => (blocks.finish(sha256::compress), 32),
        };
        ObjectId::from_bytes(&bytes[..length]).expect("supported digest length")
    }
}

/// Id git would give `data` stored as a blob.
pub(crate) fn blob_id(kind: HashKind, data: &[u8]) -> ObjectId {
    let mut hasher = Hasher::new(kind);
    hasher.update(format!("blob {}\0", data.len()).as_bytes());
    hasher.update(data);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::{Hasher, blob_id};
    use crate::HashKind;

    #[test]
    fn matches_published_digests() {
        let mut hasher = Hasher::new(HashKind::Sha1);
        hasher.update(b"abc");
        assert_eq!(
            hasher.finish().to_hex(),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        let mut hasher = Hasher::new(HashKind::Sha256);
        for _ in 0..1000 {
            hasher.update(&[b'a'; 1000]);
        }
        assert_eq!(
            hasher.finish().to_hex(),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
        assert_eq!(
            blob_id(HashKind::Sha1, b"").to_hex(),
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
        );
    }
}
