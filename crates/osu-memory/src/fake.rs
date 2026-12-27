//! In-memory stand-in for a process, for tests.

use std::{collections::BTreeMap, io};

use crate::{MemSource, Region};

#[derive(Default)]
pub struct FakeMemory {
    bytes: BTreeMap<u64, u8>,
    regions: Vec<Region>,
}

impl FakeMemory {
    /// Put `bytes` at `addr`. Reads of anything never written fail.
    pub fn write(&mut self, addr: u64, bytes: &[u8]) {
        for (offset, byte) in bytes.iter().enumerate() {
            self.bytes.insert(addr + offset as u64, *byte);
        }
    }

    /// Same as [`FakeMemory::write`], for building a fake in one expression.
    pub fn with_block(mut self, addr: u64, bytes: &[u8]) -> Self {
        self.write(addr, bytes);
        self
    }

    pub fn add_region(&mut self, region: Region) {
        self.regions.push(region);
    }

    pub fn with_region(mut self, region: Region) -> Self {
        self.add_region(region);
        self
    }
}

impl MemSource for FakeMemory {
    fn read(&self, addr: u64, buf: &mut [u8]) -> io::Result<()> {
        for (offset, byte) in buf.iter_mut().enumerate() {
            *byte = *self.bytes.get(&(addr + offset as u64)).ok_or_else(|| {
                io::Error::new(io::ErrorKind::UnexpectedEof, "unmapped fake memory")
            })?;
        }
        Ok(())
    }

    fn regions(&self) -> io::Result<Vec<Region>> {
        Ok(self.regions.clone())
    }
}
