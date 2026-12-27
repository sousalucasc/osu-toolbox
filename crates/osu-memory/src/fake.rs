//! In-memory stand-in for a process, for tests.

use std::{collections::BTreeMap, io};

use crate::signatures::CURRENT_BEATMAP_CODE;
use crate::song_select::{FILE, FOLDER, MD5, SCREEN_CODE};
use crate::{MemSource, Region};

// Where `song_select_osu` keeps things.
pub(crate) const CODE_START: u64 = 0x10_0000;
const CODE_SIZE: usize = 0x2_0000;
pub(crate) const SCREEN_NUMBER: u64 = CODE_START + 0x100;
pub(crate) const BEATMAP_POINTER: u64 = CODE_START + 0x104;
pub(crate) const MAP_OBJECT: u64 = CODE_START + 0x200;
pub(crate) const BEATMAP_CODE_AT: u64 = CODE_START + 0x1_0000;
const SCREEN_CODE_AT: u64 = BEATMAP_CODE_AT + 0x1000;
/// Screen number of the solo song select.
const SOLO_SONG_SELECT: u32 = 5;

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

    /// Lay out a .NET string object holding `text` at `object`, and point to
    /// it from `field`.
    pub fn write_dotnet_string(&mut self, field: u64, object: u64, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let characters: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
        self.write(field, &(object as u32).to_le_bytes());
        self.write(object + 4, &(units.len() as u32).to_le_bytes());
        self.write(object + 8, &characters);
    }

    fn write_u32(&mut self, addr: u64, value: u32) {
        self.write(addr, &value.to_le_bytes());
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

/// An osu! in solo song select with the given beatmap highlighted: the code
/// the readers search for, and what it leads to.
pub fn song_select_osu(md5: &str, folder: &str, file: &str) -> FakeMemory {
    let mut memory = FakeMemory::default().with_region(Region {
        start: CODE_START,
        end: CODE_START + CODE_SIZE as u64,
        readable: true,
        executable: true,
        name: None,
    });
    memory.write(CODE_START, &vec![0; CODE_SIZE]);
    memory.write(BEATMAP_CODE_AT, &code_bytes(CURRENT_BEATMAP_CODE));
    memory.write_u32(BEATMAP_CODE_AT - 12, BEATMAP_POINTER as u32);
    memory.write(SCREEN_CODE_AT, &code_bytes(SCREEN_CODE));
    memory.write_u32(SCREEN_CODE_AT - 4, SCREEN_NUMBER as u32);
    memory.write_u32(SCREEN_NUMBER, SOLO_SONG_SELECT);
    memory.write_u32(BEATMAP_POINTER, MAP_OBJECT as u32);
    memory.write_dotnet_string(MAP_OBJECT + MD5, CODE_START + 0x1000, md5);
    memory.write_dotnet_string(MAP_OBJECT + FOLDER, CODE_START + 0x2000, folder);
    memory.write_dotnet_string(MAP_OBJECT + FILE, CODE_START + 0x3000, file);
    memory
}

fn code_bytes(code: &str) -> Vec<u8> {
    code.split_whitespace()
        .map(|byte| u8::from_str_radix(byte, 16).expect("hex byte"))
        .collect()
}
