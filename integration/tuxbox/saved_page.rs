// SPDX-License-Identifier: GPL-3.0-only
//! Lossless storage for detached 64 KiB physical-page snapshots.
//! Empty means no saved contents, not a saved page of zeros.
use std::collections::TryReserveError;
use std::ptr;

const PAGE: usize = 65536;
const BLOCK: usize = 256;
const BLOCKS: usize = PAGE / BLOCK;
const MASK: usize = BLOCKS / 8;
const ZERO: [u8; BLOCK] = [0; BLOCK];

#[derive(Default)]
pub(super) enum SavedPage {
    #[default]
    Empty,
    Zero,
    Dense(Vec<u8>),
    Sparse(Vec<u8>), // mask followed by nonzero blocks in address order
}

impl SavedPage {
    pub(super) fn is_empty(&self) -> bool { matches!(self, Self::Empty) }
    pub(super) fn len(&self) -> usize { if self.is_empty() { 0 } else { PAGE } }
    pub(super) fn capacity(&self) -> usize {
        match self {
            Self::Dense(v) | Self::Sparse(v) => v.capacity(),
            _ => 0,
        }
    }

    pub(super) fn from_dense(bytes: Vec<u8>) -> Self {
        assert_eq!(bytes.len(), PAGE);
        let mut saved = Self::Dense(bytes);
        saved.compact();
        saved
    }

    /// Compact only an owned snapshot, never re-read a live guest page.
    /// Keep dense bytes on allocation failure or insufficient savings.
    pub(super) fn compact(&mut self) {
        let Self::Dense(bytes) = self else { return };
        let mut mask = [0u8; MASK];
        let mut count = 0usize;
        for (i, block) in bytes.chunks_exact(BLOCK).enumerate() {
            if block != ZERO {
                mask[i / 8] |= 1 << (i % 8);
                count += 1;
                // Require at least 25% savings including the header.
                if MASK + count * BLOCK > PAGE * 3 / 4 { return; }
            }
        }
        if count == 0 { *self = Self::Zero; return; }
        let length = MASK + count * BLOCK;
        let mut compact = Vec::new();
        if compact.try_reserve_exact(length).is_err() { return; }
        if compact.capacity() > PAGE * 3 / 4 { return; }
        compact.extend_from_slice(&mask);
        for (i, block) in bytes.chunks_exact(BLOCK).enumerate() {
            if mask[i / 8] & (1 << (i % 8)) != 0 {
                compact.extend_from_slice(block);
            }
        }
        *self = Self::Sparse(compact);
    }

    /// Restore the exact contents without a second heap allocation.
    /// SAFETY: dst must be writable for PAGE bytes, and must not overlap
    /// any saved storage. Caller must have a nonempty snapshot.
    pub(super) unsafe fn restore(&self, dst: *mut u8) {
        match self {
            Self::Empty => unreachable!("restore of absent saved page"),
            Self::Zero => unsafe { ptr::write_bytes(dst, 0, PAGE) },
            Self::Dense(bytes) => unsafe {
                ptr::copy_nonoverlapping(bytes.as_ptr(), dst, PAGE)
            },
            Self::Sparse(bytes) => {
                let mut offset = MASK;
                for i in 0..BLOCKS {
                    // SAFETY: private encoding has one block per set bit.
                    // Write each destination block exactly once.
                    unsafe {
                        let at = dst.add(i * BLOCK);
                        if bytes[i / 8] & (1 << (i % 8)) != 0 {
                            ptr::copy_nonoverlapping(bytes.as_ptr().add(offset), at, BLOCK);
                            offset += BLOCK;
                        } else {
                            ptr::write_bytes(at, 0, BLOCK);
                        }
                    }
                }
                debug_assert_eq!(offset, bytes.len());
            }
        }
    }

    /// Materialize a writable full page for a physical-page write or read
    /// into the snapshot. Allocation failure preserves the old encoding.
    pub(super) fn dense_mut(&mut self) -> Result<&mut [u8], TryReserveError> {
        if !matches!(self, Self::Dense(_)) {
            let mut dense = Vec::new();
            dense.try_reserve_exact(PAGE)?;
            dense.resize(PAGE, 0);
            if !self.is_empty() {
                // SAFETY: fresh owned, nonoverlapping PAGE-byte destination.
                unsafe { self.restore(dense.as_mut_ptr()) };
            }
            *self = Self::Dense(dense);
        }
        match self {
            Self::Dense(bytes) => Ok(bytes),
            _ => unreachable!(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn roundtrip(input: Vec<u8>) -> SavedPage {
        let expected = input.clone();
        let saved = SavedPage::from_dense(input);
        let mut out = vec![0xA5; PAGE + 2];
        unsafe { saved.restore(out.as_mut_ptr().add(1)) };
        assert_eq!(&out[1..PAGE+1], &expected);
        assert_eq!((out[0], out[PAGE+1]), (0xA5, 0xA5));
        assert_eq!(saved.len(), PAGE);
        saved
    }

    #[test]
    fn absent_zero_sparse_and_dense_are_distinct() {
        let empty = SavedPage::default();
        assert!(empty.is_empty());
        assert_eq!(empty.len(), 0);
        let zero = roundtrip(vec![0; PAGE]);
        assert!(!zero.is_empty());
        assert_eq!(zero.capacity(), 0);
        let dense = roundtrip(vec![0x5a; PAGE]);
        assert!(matches!(dense, SavedPage::Dense(_)));
        assert!(dense.capacity() >= PAGE);
        let mut data = vec![0; PAGE];
        data[0] = 1;
        data[PAGE-1] = 255;
        let sparse = roundtrip(data);
        assert!(matches!(sparse, SavedPage::Sparse(_)));
        assert_eq!(sparse.capacity(), MASK + 2*BLOCK);
    }

    #[test]
    fn partial_writes_preserve_every_other_byte() {
        for input in [vec![0; PAGE], {
            let mut v = vec![0; PAGE];
            v[17] = 42; v[PAGE-3] = 99; v
        }, vec![17; PAGE]] {
            let mut expected = input.clone();
            let mut saved = SavedPage::from_dense(input);
            for (start, end) in [(0, 1), (255, 259), (PAGE-7, PAGE)] {
                saved.dense_mut().unwrap()[start..end].fill(123);
                expected[start..end].fill(123);
            }
            saved.compact();
            let mut out = vec![0; PAGE];
            unsafe { saved.restore(out.as_mut_ptr()) };
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn deterministic_differential_across_occupancies() {
        let mut rng = 0x18af_cc72_d99u64;
        for occupancy in [0, 1, 16, 64, 128, 191, 192, 255, 256] {
            for _ in 0..16 {
                let mut input = vec![0; PAGE];
                let mut blocks: Vec<usize> = (0..BLOCKS).collect();
                for i in 0..occupancy {
                    rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let j = i + (rng >> 32) as usize % (BLOCKS-i);
                    blocks.swap(i,j);
                    let offset = blocks[i] * BLOCK;
                    for v in &mut input[offset..offset+BLOCK] {
                        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                        *v = (rng >> 32) as u8;
                    }
                    input[offset] |= 1;
                }
                let saved = roundtrip(input);
                if occupancy <= 191 {
                    assert!(saved.capacity() <= PAGE*3/4);
                } else {
                    assert!(matches!(saved, SavedPage::Dense(_)));
                }
            }
        }
    }
}
