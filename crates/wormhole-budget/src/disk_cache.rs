// SPDX-License-Identifier: GPL-3.0-only
//! Disposable, bounded Linux disk cache. The caller supplies complete
//! canonical identities and validates artifact semantics before use.
//! The directory must be private to trusted cooperating processes.
use crate::singleflight::Key;
use std::collections::{BTreeSet, HashMap};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAGIC: &[u8; 8] = b"WHCACHE1";
const HEADER: usize = 52;
const SUFFIX: &str = ".whc";
const STAGE: &str = ".wormhole-stage";
const LOCK: &str = ".wormhole-lock";

// Linux flock; never unlink or replace the lock inode. The open file
// description is held for the lifetime of the cache, including on panic.
extern "C" { fn flock(fd: std::ffi::c_int, operation: std::ffi::c_int) -> std::ffi::c_int; }

#[derive(Clone, Copy, Debug)]
pub struct CacheLimits {
    pub max_payload: usize,
    /// Logical resident record bytes, including headers.
    pub max_bytes: u64,
    pub max_entries: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CacheStats {
    pub bytes: u64,
    pub entries: usize,
}

#[derive(Clone, Copy)]
struct Meta { size: u64, stamp: u128 }

#[derive(Default)]
struct Index {
    records: HashMap<Key, Meta>,
    lru: BTreeSet<(u128, Key)>,
    bytes: u64,
    clock: u128,
}

impl Index {
    fn remove(&mut self, key: &Key) {
        if let Some(old) = self.records.remove(key) {
            self.bytes -= old.size;
            self.lru.remove(&(old.stamp, *key));
        }
    }

    fn next_stamp(&mut self) -> u128 {
        // u128 cannot exhaust in any realistic process lifetime.
        self.clock = self.clock.checked_add(1).expect("cache clock exhausted");
        self.clock
    }

    fn insert(&mut self, key: Key, size: u64) {
        self.remove(&key);
        let stamp = self.next_stamp();
        self.records.insert(key, Meta { size, stamp });
        self.lru.insert((stamp, key));
        self.bytes += size;
    }

    fn touch(&mut self, key: &Key) {
        if let Some(old) = self.records.get(key).copied() {
            self.lru.remove(&(old.stamp, *key));
            let stamp = self.next_stamp();
            self.records.get_mut(key).expect("known record").stamp = stamp;
            self.lru.insert((stamp, *key));
        }
    }
}

fn filename(key: &Key) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut name = String::with_capacity(64 + SUFFIX.len());
    for byte in key {
        name.push(HEX[(byte >> 4) as usize] as char);
        name.push(HEX[(byte & 15) as usize] as char);
    }
    name.push_str(SUFFIX);
    name
}

fn decode(name: &str) -> Option<Key> {
    let chars = name.strip_suffix(SUFFIX)?.as_bytes();
    if chars.len() != 64 { return None; }
    fn nibble(c: u8) -> Option<u8> {
        match c { b'0'..=b'9' => Some(c-b'0'), b'a'..=b'f' => Some(c-b'a'+10), _ => None }
    }
    let mut key = [0; 32];
    for (out, pair) in key.iter_mut().zip(chars.chunks_exact(2)) {
        *out = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    Some(key)
}

fn unlink(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) { let _ = unlink(&self.0); }
}

pub struct DiskCache {
    root: PathBuf,
    limits: CacheLimits,
    index: Mutex<Index>,
    writer: Mutex<()>,
    _owner: File,
}

impl DiskCache {
    /// One cooperating owner per directory. Other processes get an error,
    /// not a second inconsistent eviction index. Cache failure is optional
    /// at the integration boundary: fall back to compilation.
    pub fn open(root: impl AsRef<Path>, limits: CacheLimits) -> io::Result<Self> {
        if limits.max_entries == 0 || limits.max_bytes < HEADER as u64 ||
            limits.max_payload as u64 > u64::MAX - HEADER as u64 {
            return Err(invalid("invalid cache limits"));
        }
        fs::create_dir_all(root.as_ref())?;
        let root = root.as_ref().canonicalize()?;
        let owner = OpenOptions::new().read(true).write(true).create(true)
            .truncate(false).open(root.join(LOCK))?;
        // LOCK_EX | LOCK_NB. No unsafe memory access; fd remains live.
        if unsafe { flock(owner.as_raw_fd(), 2 | 4) } != 0 {
            return Err(io::Error::last_os_error());
        }
        unlink(&root.join(STAGE))?;
        let mut index = Index::default();
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(key) = name.to_str().and_then(decode) else { continue; };
            if !entry.file_type()?.is_file() {
                return Err(invalid("non-regular cache record"));
            }
            let size = entry.metadata()?.len();
            if size < HEADER as u64 || size - HEADER as u64 > limits.max_payload as u64 ||
                size > limits.max_bytes {
                unlink(&entry.path())?;
                continue;
            }
            Self::make_room(&root, limits, &mut index, &key, size)?;
            index.insert(key, size);
        }
        Ok(Self { root, limits, index: Mutex::new(index), writer: Mutex::new(()), _owner: owner })
    }

    fn make_room(root: &Path, limits: CacheLimits, index: &mut Index, key: &Key, size: u64)
        -> io::Result<()>
    {
        let old = index.records.get(key).map(|m| m.size);
        while index.bytes - old.unwrap_or(0) > limits.max_bytes - size ||
            index.records.len() - usize::from(old.is_some()) >= limits.max_entries {
            let victim = index.lru.iter().find(|(_, k)| k != key)
                .map(|(_, k)| *k).expect("room must have a victim");
            unlink(&root.join(filename(&victim)))?;
            index.remove(&victim);
        }
        Ok(())
    }

    pub fn stats(&self) -> CacheStats {
        let index = self.index.lock().expect("cache index poisoned");
        CacheStats { bytes: index.bytes, entries: index.records.len() }
    }

    /// Indexed miss performs no filesystem access. Hits read one file;
    /// never hold the metadata mutex while reading the payload.
    pub fn load(&self, key: &Key) -> io::Result<Option<Vec<u8>>> {
        self.load_bounded(key, self.limits.max_payload as u64)
    }

    /// Reject an oversized record before allocating its payload. The
    /// caller's temporary reservation must cover this bound and overhead.
    pub fn load_bounded(&self, key: &Key, max_payload: u64) -> io::Result<Option<Vec<u8>>> {
        if !self.index.lock().expect("cache index poisoned").records.contains_key(key) {
            return Ok(None);
        }
        let mut file = match File::open(self.root.join(filename(key))) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let meta = file.metadata()?;
        let size = meta.len();
        if !meta.is_file() || size < HEADER as u64 || size > self.limits.max_bytes ||
            size - HEADER as u64 > self.limits.max_payload as u64 { return Ok(None); }
        let mut header = [0; HEADER];
        if !read_full(&mut file, &mut header)? { return Ok(None); }
        if &header[..8] != MAGIC || &header[8..40] != key { return Ok(None); }
        let length = u64::from_le_bytes(header[40..48].try_into().expect("fixed header"));
        if length != size - HEADER as u64 || length > max_payload { return Ok(None); }
        let expected = u32::from_le_bytes(header[48..52].try_into().expect("fixed header"));
        let mut payload = Vec::new();
        payload.try_reserve_exact(length as usize).map_err(io::Error::other)?;
        if payload.capacity() as u64 > max_payload { return Ok(None); }
        payload.resize(length as usize, 0);
        if !read_full(&mut file, &mut payload)? || checksum(&payload) != expected {
            return Ok(None);
        }
        let mut extra = [0; 1];
        if file.read(&mut extra)? != 0 { return Ok(None); }
        self.index.lock().expect("cache index poisoned").touch(key);
        Ok(Some(payload))
    }

    /// Single-file publication eliminates split checksum/data generations.
    /// No synchronous flush: this disposable cache may miss after power
    /// loss, but malformed records are rejected on load.
    pub fn store(&self, key: Key, payload: &[u8]) -> io::Result<()> {
        if payload.len() > self.limits.max_payload {
            return Err(invalid("payload exceeds entry limit"));
        }
        let size = HEADER as u64 + payload.len() as u64;
        if size > self.limits.max_bytes { return Err(invalid("record exceeds total limit")); }
        let mut header = [0; HEADER];
        header[..8].copy_from_slice(MAGIC);
        header[8..40].copy_from_slice(&key);
        header[40..48].copy_from_slice(&(payload.len() as u64).to_le_bytes());
        header[48..52].copy_from_slice(&checksum(payload).to_le_bytes());
        let _writer = self.writer.lock().expect("cache writer poisoned");
        let stage = Stage(self.root.join(STAGE));
        let mut file = OpenOptions::new().write(true).create_new(true).open(&stage.0)?;
        file.write_all(&header)?;
        file.write_all(payload)?;
        drop(file);
        let mut index = self.index.lock().expect("cache index poisoned");
        Self::make_room(&self.root, self.limits, &mut index, &key, size)?;
        fs::rename(&stage.0, self.root.join(filename(&key)))?;
        index.insert(key, size);
        Ok(())
    }
}

fn read_full(file: &mut File, bytes: &mut [u8]) -> io::Result<bool> {
    match file.read_exact(bytes) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e),
    }
}

// CRC32C detects accidental corruption, not hostile modifications.
// The identity digest is a separate, caller-provided cryptographic key.
const fn table() -> [u32; 256] {
    let mut result = [0; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0x82f63b78 } else { c >> 1 };
            bit += 1;
        }
        result[i] = c;
        i += 1;
    }
    result
}
const TABLE: [u32; 256] = table();

fn portable(bytes: &[u8]) -> u32 {
    let mut c = !0u32;
    for &byte in bytes {
        c = TABLE[((c ^ byte as u32) & 255) as usize] ^ (c >> 8);
    }
    !c
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "sse4.2")]
unsafe fn accelerated(bytes: &[u8]) -> u32 {
    use std::arch::x86_64::{_mm_crc32_u64, _mm_crc32_u8};
    let mut c = u32::MAX as u64;
    let mut chunks = bytes.chunks_exact(8);
    for chunk in &mut chunks {
        c = _mm_crc32_u64(c, u64::from_le_bytes(chunk.try_into().expect("eight bytes")));
    }
    let mut c = c as u32;
    for &byte in chunks.remainder() { c = _mm_crc32_u8(c, byte); }
    !c
}

fn checksum(bytes: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("sse4.2") {
        // Runtime feature detection protects older x86-64 hosts.
        return unsafe { accelerated(bytes) };
    }
    portable(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            loop {
                let path = std::env::temp_dir().join(format!("wormhole-cache-{}-{}",
                    std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
                match fs::create_dir(&path) {
                    Ok(()) => return Self(path),
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                    Err(e) => panic!("temp dir: {e}"),
                }
            }
        }
    }
    impl Drop for Temp { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }

    fn key(n: u8) -> Key { [n; 32] }
    fn limits() -> CacheLimits { CacheLimits { max_payload: 64, max_bytes: 232, max_entries: 4 } }

    #[test]
    fn checksum_known_vector_and_differential() {
        assert_eq!(portable(b"123456789"), 0xe3069283);
        assert_eq!(checksum(b"123456789"), 0xe3069283);
        let mut bytes = vec![0u8; 4096];
        let mut seed = 0x12345678u32;
        for byte in &mut bytes {
            seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
            *byte = seed as u8;
        }
        for n in 0..=bytes.len() { assert_eq!(checksum(&bytes[..n]), portable(&bytes[..n])); }
    }

    #[test]
    fn roundtrip_reopen_and_exclusive_owner() {
        let t = Temp::new();
        let c = DiskCache::open(&t.0, limits()).unwrap();
        assert!(DiskCache::open(&t.0, limits()).is_err());
        assert_eq!(c.load(&key(1)).unwrap(), None);
        c.store(key(1), b"shader").unwrap();
        c.store(key(2), b"").unwrap();
        assert_eq!(c.load(&key(1)).unwrap().as_deref(), Some(&b"shader"[..]));
        assert_eq!(c.stats(), CacheStats { bytes: 110, entries: 2 });
        drop(c);
        fs::write(t.0.join(STAGE), b"abandoned").unwrap();
        let c = DiskCache::open(&t.0, limits()).unwrap();
        assert!(!t.0.join(STAGE).exists());
        assert_eq!(c.load(&key(1)).unwrap().unwrap(), b"shader");
        assert_eq!(c.load(&key(2)).unwrap().unwrap(), b"");
    }

    #[test]
    fn byte_and_entry_limits_lru_and_replacement() {
        let t = Temp::new();
        let c = DiskCache::open(&t.0, CacheLimits { max_payload: 80, max_bytes: 180, max_entries: 2 }).unwrap();
        c.store(key(1), &[1; 8]).unwrap();
        c.store(key(2), &[2; 8]).unwrap();
        c.load(&key(1)).unwrap().unwrap();
        c.store(key(3), &[3; 8]).unwrap();
        assert!(c.load(&key(2)).unwrap().is_none());
        assert_eq!(c.stats(), CacheStats { bytes: 120, entries: 2 });
        c.store(key(1), &[4; 80]).unwrap();
        assert!(c.load(&key(3)).unwrap().is_none());
        assert_eq!(c.stats(), CacheStats { bytes: 132, entries: 1 });
        assert_eq!(c.load(&key(1)).unwrap().unwrap(), &[4; 80]);
        assert!(c.store(key(1), &[0; 81]).is_err());
        assert_eq!(c.stats().bytes, 132);
    }

    #[test]
    fn corruption_and_wrong_identity_rejected() {
        let t = Temp::new();
        let c = DiskCache::open(&t.0, limits()).unwrap();
        let p = t.0.join(filename(&key(1)));
        for offset in [0, 8, 40, 48, HEADER] {
            c.store(key(1), b"code").unwrap();
            let mut bad = fs::read(&p).unwrap();
            bad[offset] ^= 1;
            fs::write(&p, bad).unwrap();
            assert!(c.load(&key(1)).unwrap().is_none());
        }
        c.store(key(1), b"code").unwrap();
        let mut bad = fs::read(&p).unwrap();
        bad.pop();
        fs::write(&p, bad).unwrap();
        assert!(c.load(&key(1)).unwrap().is_none());
        c.store(key(1), b"fixed").unwrap();
        assert_eq!(c.load(&key(1)).unwrap().unwrap(), b"fixed");
    }

    #[test]
    fn restart_with_smaller_limits_and_unknown_files() {
        let t = Temp::new();
        let c = DiskCache::open(&t.0, limits()).unwrap();
        c.store(key(1), &[0;64]).unwrap();
        c.store(key(2), &[0;64]).unwrap();
        drop(c);
        fs::write(t.0.join("unrelated"), b"keep").unwrap();
        let c = DiskCache::open(&t.0, CacheLimits { max_payload: 8, max_bytes: 60, max_entries: 1 }).unwrap();
        assert_eq!(c.stats(), CacheStats { bytes: 0, entries: 0 });
        assert_eq!(fs::read(t.0.join("unrelated")).unwrap(), b"keep");
        c.store(key(3), &[3;8]).unwrap();
        assert_eq!(c.stats().bytes, 60);
    }

    #[test]
    fn concurrent_publication_and_reads() {
        let t = Temp::new();
        let c = DiskCache::open(&t.0, limits()).unwrap();
        c.store(key(1), &[1;32]).unwrap();
        std::thread::scope(|s| {
            for id in 2..6u8 {
                let c = &c;
                s.spawn(move || {
                    for _ in 0..100 {
                        c.store(key(1), &[id;32]).unwrap();
                        let result = c.load(&key(1)).unwrap().unwrap();
                        assert_eq!(result.len(), 32);
                        assert!(result.iter().all(|&b| b == result[0]));
                        assert!((1..6).contains(&result[0]));
                    }
                });
            }
        });
        assert_eq!(c.stats(), CacheStats { bytes: 84, entries: 1 });
    }

    #[test]
    fn key_encoding_and_invalid_limits() {
        for byte in 0..=255 { let k = key(byte); assert_eq!(decode(&filename(&k)), Some(k)); }
        assert!(decode("../escape.whc").is_none());
        let t = Temp::new();
        assert!(DiskCache::open(&t.0, CacheLimits { max_payload: 0, max_bytes: 0, max_entries: 0 }).is_err());
    }
}
