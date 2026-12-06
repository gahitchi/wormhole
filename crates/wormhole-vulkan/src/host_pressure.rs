// SPDX-License-Identifier: GPL-3.0-only
//! Conservative Linux host RAM admission for GPU backing and CPU snapshots.
//! MemAvailable is a live estimate, not a reservation or process/cgroup limit.
pub(crate) fn available_from_meminfo(text: &str) -> Option<u64> {
    let mut found = None;
    for line in text.lines() {
        let Some(value) = line.strip_prefix("MemAvailable:") else { continue };
        if found.is_some() { return None; }
        let mut fields = value.split_whitespace();
        let kib = fields.next()?.parse::<u64>().ok()?;
        if fields.next()? != "kB" || fields.next().is_some() { return None; }
        found = Some(kib.checked_mul(1024)?);
    }
    found
}

pub(crate) fn fits(available: Option<u64>, reserve: Option<u64>, additional: u64) -> bool {
    match reserve {
        None => true,
        Some(reserve) => available.is_some_and(|available|
            reserve.checked_add(additional).is_some_and(|needed| needed <= available)),
    }
}

pub(crate) fn allows(reserve: Option<u64>, additional: u64) -> bool {
    if reserve.is_none() || additional == 0 { return true; }
    let available = std::fs::read_to_string("/proc/meminfo").ok()
        .and_then(|text| available_from_meminfo(&text));
    fits(available, reserve, additional)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_memavailable_and_overflow() {
        assert_eq!(available_from_meminfo("MemFree: 1 kB\nMemAvailable: 8192 kB\n"),Some(8388608));
        for invalid in ["MemFree: 42 kB", "MemAvailable: 1 MB", "MemAvailable: 1 kB junk",
            "MemAvailable: 1 kB\nMemAvailable: 2 kB", "MemAvailable: 18446744073709551615 kB",
            "MemAvailable: -1 kB"] {
            assert_eq!(available_from_meminfo(invalid),None);
        }
    }
    #[test]
    fn reserve_is_never_double_counted_and_unknown_fails_closed() {
        assert!(fits(Some(100),Some(25),75));
        assert!(!fits(Some(100),Some(25),76));
        assert!(!fits(Some(5),Some(25),0));
        assert!(!fits(None,Some(0),1));
        assert!(fits(None,None,u64::MAX));
        assert!(!fits(Some(u64::MAX),Some(u64::MAX),1));
    }
}
