// SPDX-License-Identifier: GPL-3.0-only
//! Synthetic guest VA allocator. Addresses are not Vulkan device addresses.
use crate::Result;
use std::collections::BTreeMap;

const ALIGN: u64 = 65536;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Span { pub backing: u64, pub offset: u64, pub size: u64 }
#[derive(Clone, Copy, Debug)]
struct Backing { size: u64, resident: bool }
#[derive(Debug)]
pub struct AddressSpace {
    next: u64,
    budget: u64,
    used: u64,
    committed: u64,
    mappings: BTreeMap<u64, Span>,
    backing: BTreeMap<u64, Backing>,
}
impl AddressSpace {
    pub fn new(budget: u64) -> Self {
        Self { next: ALIGN, budget, used: 0, committed: 0,
            mappings: BTreeMap::new(), backing: BTreeMap::new() }
    }
    fn reserve(&mut self, size: u64) -> Result<u64> {
        if size == 0 { return Err("zero-sized mapping".into()); }
        let rounded = size.checked_add(ALIGN - 1).ok_or("VA size overflow")? & !(ALIGN - 1);
        let base = self.next;
        self.next = base.checked_add(rounded).ok_or("VA exhausted")?;
        Ok(base)
    }
    pub fn allocate(&mut self, size: u64) -> Result<u64> {
        let total = self.committed.checked_add(size).ok_or("budget overflow")?;
        if total > self.budget { return Err("allocation budget exceeded".into()); }
        let base = self.reserve(size)?;
        self.backing.insert(base, Backing { size, resident: true });
        self.mappings.insert(base, Span { backing: base, offset: 0, size });
        self.committed = total;
        self.used += size;
        Ok(base)
    }
    fn locate(&self, address: u64, size: u64) -> Result<Span> {
        if size == 0 { return Err("zero-sized access".into()); }
        let (&base, mapping) = self.mappings.range(..=address).next_back().ok_or("unmapped VA")?;
        let relative = address - base;
        if relative.checked_add(size).ok_or("range overflow")? > mapping.size {
            return Err("access crosses mapping boundary".into());
        }
        Ok(Span { backing: mapping.backing, offset: mapping.offset + relative, size })
    }
    pub fn alias(&mut self, source: u64, size: u64) -> Result<u64> {
        let span = self.locate(source, size)?;
        let base = self.reserve(size)?;
        self.mappings.insert(base, span);
        Ok(base)
    }
    pub fn resolve(&self, address: u64, size: u64) -> Result<Span> {
        let span = self.locate(address, size)?;
        if !self.backing[&span.backing].resident { return Err("nonresident backing".into()); }
        Ok(span)
    }
    pub fn set_resident(&mut self, base: u64, resident: bool) -> Result<()> {
        let mapping = self.mappings.get(&base).ok_or("unknown mapping")?;
        let backing = self.backing.get_mut(&mapping.backing).ok_or("missing backing")?;
        if backing.resident != resident {
            if resident {
                let total = self.used.checked_add(backing.size).ok_or("residency overflow")?;
                if total > self.budget { return Err("resident budget exceeded".into()); }
                self.used = total;
            } else { self.used -= backing.size; }
            backing.resident = resident;
        }
        Ok(())
    }
    pub fn unmap(&mut self, base: u64) -> Result<()> {
        let span = self.mappings.remove(&base).ok_or("unknown mapping")?;
        if !self.mappings.values().any(|m| m.backing == span.backing) {
            let b = self.backing.remove(&span.backing).ok_or("missing backing")?;
            self.committed -= b.size;
            if b.resident { self.used -= b.size; }
        }
        Ok(())
    }
    pub fn resident_bytes(&self) -> u64 { self.used }
    pub fn resident_backings(&self) -> impl Iterator<Item=(u64,u64)> + '_ {
        self.backing.iter().filter(|(_,b)| b.resident).map(|(&id,b)| (id,b.size))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn alias_lifetime_and_residency() {
        let mut m = AddressSpace::new(64);
        let a = m.allocate(64).unwrap();
        let b = m.alias(a+16,16).unwrap();
        assert_eq!(m.resolve(b,16).unwrap(),Span{backing:a,offset:16,size:16});
        assert!(m.allocate(1).is_err());
        assert!(m.resolve(b+12,8).is_err());
        m.set_resident(b,false).unwrap();
        assert_eq!(m.resident_bytes(),0);
        assert!(m.resolve(a,4).is_err());
        m.set_resident(a,true).unwrap();
        m.unmap(a).unwrap();
        assert!(m.resolve(a,4).is_err());
        assert_eq!(m.resident_bytes(),64);
        assert!(m.resolve(b,4).is_ok());
        m.unmap(b).unwrap();
        assert_eq!(m.resident_bytes(),0);
        assert_ne!(m.allocate(64).unwrap(),a);
    }
    #[test]
    fn rejects_bad_ranges() {
        let mut m=AddressSpace::new(u64::MAX);
        assert!(m.allocate(0).is_err());
        assert!(m.allocate(u64::MAX).is_err());
        let a=m.allocate(8).unwrap();
        assert!(m.alias(a+4,8).is_err());
        assert!(m.resolve(a,u64::MAX).is_err());
    }
}
