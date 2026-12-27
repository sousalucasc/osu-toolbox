//! The memory-source trait and the typed reads built on top of it.

use std::{io, path::PathBuf};

/// The longest .NET string we are willing to read, in UTF-16 units.
const LONGEST_TEXT: u32 = 512;

/// Where a .NET string keeps its length and its characters, relative to
/// the object's address.
const STRING_LENGTH_OFFSET: u64 = 4;
const STRING_CHARS_OFFSET: u64 = 8;

/// One mapped range of the target's address space.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub start: u64,
    pub end: u64,
    pub readable: bool,
    pub executable: bool,
    pub name: Option<PathBuf>,
}

pub trait MemSource {
    /// Fill `buf` with the bytes starting at `addr`.
    fn read(&self, addr: u64, buf: &mut [u8]) -> io::Result<()>;
    /// All mapped regions, used by the signature scan.
    fn regions(&self) -> io::Result<Vec<Region>>;
}

// Typed reads. osu! stable is a 32-bit little-endian .NET program, so
// pointers are 4 bytes even though this program is 64-bit.

pub fn read_u32(source: &impl MemSource, addr: u64) -> io::Result<u32> {
    let mut bytes = [0; 4];
    source.read(addr, &mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

pub fn read_i32(source: &impl MemSource, addr: u64) -> io::Result<i32> {
    let mut bytes = [0; 4];
    source.read(addr, &mut bytes)?;
    Ok(i32::from_le_bytes(bytes))
}

pub fn read_f32(source: &impl MemSource, addr: u64) -> io::Result<f32> {
    let mut bytes = [0; 4];
    source.read(addr, &mut bytes)?;
    Ok(f32::from_le_bytes(bytes))
}

pub fn read_f64(source: &impl MemSource, addr: u64) -> io::Result<f64> {
    let mut bytes = [0; 8];
    source.read(addr, &mut bytes)?;
    Ok(f64::from_le_bytes(bytes))
}

/// Read a 32-bit pointer stored at `addr`.
pub fn read_ptr(source: &impl MemSource, addr: u64) -> io::Result<u64> {
    Ok(u64::from(read_u32(source, addr)?))
}

/// Read the .NET string that the pointer stored at `addr` leads to.
///
/// A null pointer or a length above 512 units is `InvalidData`: in a live
/// process that means the field is not set yet, or the address is wrong.
pub fn read_string(source: &impl MemSource, addr: u64) -> io::Result<String> {
    let text = read_ptr(source, addr)?;
    if text == 0 {
        return Err(invalid_data("string pointer is null"));
    }
    let length = read_u32(source, text + STRING_LENGTH_OFFSET)?;
    if length > LONGEST_TEXT {
        return Err(invalid_data("string is too long"));
    }

    let mut bytes = vec![0; length as usize * 2];
    source.read(text + STRING_CHARS_OFFSET, &mut bytes)?;
    let units: Vec<u16> = bytes
        .as_chunks()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16(&units).map_err(|_| invalid_data("string is not valid UTF-16"))
}

fn invalid_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeMemory;

    #[test]
    fn typed_reads_are_little_endian() {
        let mut memory = FakeMemory::default();
        memory.write(0x10, &0x2000_u32.to_le_bytes());
        memory.write(0x20, &(-15_i32).to_le_bytes());
        memory.write(0x30, &8.5_f32.to_le_bytes());
        memory.write(0x40, &(-7.4_f64).to_le_bytes());
        assert_eq!(read_ptr(&memory, 0x10).unwrap(), 0x2000);
        assert_eq!(read_i32(&memory, 0x20).unwrap(), -15);
        assert_eq!(read_f32(&memory, 0x30).unwrap(), 8.5);
        assert_eq!(read_f64(&memory, 0x40).unwrap(), -7.4);
        assert!(read_i32(&memory, 0x99).is_err());
    }

    /// Lay out a .NET string object at `object`, pointed to from `field`.
    fn put_string(memory: &mut FakeMemory, field: u64, object: u64, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        memory.write(field, &(object as u32).to_le_bytes());
        memory.write(object + 4, &(units.len() as u32).to_le_bytes());
        for (index, unit) in units.iter().enumerate() {
            memory.write(object + 8 + index as u64 * 2, &unit.to_le_bytes());
        }
    }

    #[test]
    fn reads_a_dotnet_string_through_its_pointer() {
        let mut memory = FakeMemory::default();
        put_string(&mut memory, 0x100, 0x2000, "Songs/map ♪.osu");
        assert_eq!(read_string(&memory, 0x100).unwrap(), "Songs/map ♪.osu");
    }

    #[test]
    fn rejects_null_and_oversized_strings() {
        let mut memory = FakeMemory::default();
        memory.write(0x100, &0_u32.to_le_bytes());
        assert_eq!(
            read_string(&memory, 0x100).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );

        memory.write(0x200, &0x3000_u32.to_le_bytes());
        memory.write(0x3004, &513_u32.to_le_bytes());
        assert_eq!(
            read_string(&memory, 0x200).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
