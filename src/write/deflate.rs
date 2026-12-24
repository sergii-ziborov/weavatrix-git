//! A small zlib writer: LZ77 with short hash chains and the fixed code, or
//! stored blocks where that is smaller. Any valid stream is legal in git; the
//! caller reads each one back before it is used.

use crate::inflate::{DIST_BASE, DIST_EXTRA, LENGTH_BASE, LENGTH_EXTRA, adler32};

const WINDOW: usize = 32 * 1024;
const MIN_MATCH: usize = 3;
const MAX_MATCH: usize = 258;
const MAX_CHAIN: usize = 32;
const HASH_BITS: u32 = 15;
const NONE: usize = usize::MAX;

pub(super) fn zlib(data: &[u8]) -> Vec<u8> {
    let mut packed = compressed(data);
    let stored_size = data.len() + 5 * data.len().div_ceil(0xffff).max(1);
    if packed.len() > stored_size {
        packed = stored(data);
    }
    let mut out = Vec::with_capacity(packed.len() + 6);
    out.extend([0x78, 0x01]);
    out.extend(packed);
    out.extend(adler32(data).to_be_bytes());
    out
}

fn stored(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    let blocks = data.len().div_ceil(0xffff).max(1);
    for i in 0..blocks {
        let from = i * 0xffff;
        let block = &data[from..data.len().min(from + 0xffff)];
        out.push(u8::from(i + 1 == blocks));
        let length = u16::try_from(block.len()).expect("a block fits u16");
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend(block);
    }
    out
}

/// Bits go in from the lowest one up.
struct Bits {
    out: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        self.held |= u64::from(value) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.out.push((self.held & 0xff) as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    /// A Huffman code goes in from its highest bit.
    fn code(&mut self, code: u32, count: u32) {
        self.put(code.reverse_bits() >> (32 - count), count);
    }

    /// A literal or length symbol in the fixed code.
    fn symbol(&mut self, symbol: u32) {
        match symbol {
            0..144 => self.code(0x30 + symbol, 8),
            144..256 => self.code(0x190 + symbol - 144, 9),
            256..280 => self.code(symbol - 256, 7),
            _ => self.code(0xc0 + symbol - 280, 8),
        }
    }

    fn copy(&mut self, length: usize, distance: usize) {
        let (slot, extra) = slot(&LENGTH_BASE, length);
        self.symbol(257 + slot);
        self.put(extra, u32::from(LENGTH_EXTRA[slot as usize]));
        let (slot, extra) = self::slot(&DIST_BASE, distance);
        self.code(slot, 5);
        self.put(extra, u32::from(DIST_EXTRA[slot as usize]));
    }
}

/// The last base not above `value`, and how far above it the value is.
fn slot(bases: &[usize], value: usize) -> (u32, u32) {
    let slot = bases.partition_point(|base| *base <= value) - 1;
    let number = |value: usize| u32::try_from(value).expect("small");
    (number(slot), number(value - bases[slot]))
}

/// Earlier places with the same first three bytes, newest first.
struct Chains {
    head: Vec<usize>,
    previous: Vec<usize>,
}

impl Chains {
    fn key(data: &[u8], at: usize) -> usize {
        let bytes = u32::from_le_bytes([data[at], data[at + 1], data[at + 2], 0]);
        (bytes.wrapping_mul(0x9E37_79B1) >> (32 - HASH_BITS)) as usize
    }

    fn insert(&mut self, data: &[u8], at: usize) {
        if at + MIN_MATCH <= data.len() {
            let key = Self::key(data, at);
            self.previous[at % WINDOW] = self.head[key];
            self.head[key] = at;
        }
    }

    /// The longest earlier copy of what is at `at`: length and distance.
    fn best(&self, data: &[u8], at: usize) -> (usize, usize) {
        let most = (data.len() - at).min(MAX_MATCH);
        if most < MIN_MATCH {
            return (0, 0);
        }
        let mut best = (0, 0);
        let mut place = self.head[Self::key(data, at)];
        for _ in 0..MAX_CHAIN {
            if place == NONE || at - place > WINDOW {
                break;
            }
            let same = data[place..]
                .iter()
                .zip(&data[at..at + most])
                .take_while(|(a, b)| a == b)
                .count();
            if same > best.0 {
                best = (same, at - place);
                if same == most {
                    break;
                }
            }
            let next = self.previous[place % WINDOW];
            // A slot that was used again points forward.
            if next == NONE || next >= place {
                break;
            }
            place = next;
        }
        if best.0 < MIN_MATCH { (0, 0) } else { best }
    }
}

/// One block in the fixed code.
fn compressed(data: &[u8]) -> Vec<u8> {
    let mut bits = Bits {
        out: Vec::with_capacity(data.len() / 2),
        held: 0,
        count: 0,
    };
    bits.put(0b011, 3);
    let mut chains = Chains {
        head: vec![NONE; 1 << HASH_BITS],
        previous: vec![NONE; WINDOW],
    };
    let mut at = 0;
    let mut found = (0, 0);
    let mut looked = false;
    while at < data.len() {
        if !looked {
            found = chains.best(data, at);
        }
        looked = false;
        chains.insert(data, at);
        if found.0 > 0 && at + 1 < data.len() && found.0 < 32 {
            // One byte later there may be a longer copy.
            let next = chains.best(data, at + 1);
            if next.0 > found.0 {
                bits.symbol(u32::from(data[at]));
                at += 1;
                found = next;
                looked = true;
                continue;
            }
        }
        if found.0 == 0 {
            bits.symbol(u32::from(data[at]));
            at += 1;
        } else {
            bits.copy(found.0, found.1);
            for inside in at + 1..at + found.0 {
                chains.insert(data, inside);
            }
            at += found.0;
        }
    }
    bits.symbol(256);
    bits.put(0, 7);
    bits.out
}

#[cfg(test)]
mod tests {
    use super::{stored, zlib};
    use crate::inflate;

    fn round(data: &[u8]) -> usize {
        let packed = zlib(data);
        let (back, used) = inflate::zlib(&packed, data.len()).unwrap();
        assert_eq!(used, packed.len());
        assert!(back == data, "{} bytes", data.len());
        packed.len()
    }

    #[test]
    fn every_stream_reads_back() {
        let mut state = 0x1234_5678_9abc_def1_u64;
        let mut random = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for length in (0..600).chain([4096, 32_767, 32_768, 32_769, 65_535, 65_536, 200_000]) {
            for alphabet in [1, 2, 5, 256] {
                let data: Vec<u8> = (0..length)
                    .map(|_| (random() % alphabet).to_le_bytes()[0] ^ 0xf0)
                    .collect();
                round(&data);
            }
        }
    }

    #[test]
    fn copies_at_every_distance_and_length() {
        for distance in [1, 2, 3, 4, 255, 32_767, 32_768, 32_769] {
            for length in [3, 4, 10, 11, 257, 258, 259, 600] {
                let mut data: Vec<u8> = (0..distance)
                    .map(|i: usize| (i.wrapping_mul(2_654_435_761) >> 13).to_le_bytes()[0])
                    .collect();
                let copy: Vec<u8> = (0..length).map(|i| data[i % distance]).collect();
                data.extend(copy);
                data.push(7);
                round(&data);
            }
        }
    }

    #[test]
    fn text_shrinks_and_noise_is_stored() {
        let text = include_str!("deflate.rs").repeat(3);
        assert!(round(text.as_bytes()) * 6 < text.len());
        let mut noise = Vec::new();
        for i in 0_u32..5000 {
            noise.extend(crate::hash::blob_id(crate::HashKind::Sha1, &i.to_be_bytes()).as_bytes());
        }
        assert!(round(&noise) <= noise.len() + 6 + 5 * 2);
        assert_eq!(stored(b"").len(), 5);
    }
}
