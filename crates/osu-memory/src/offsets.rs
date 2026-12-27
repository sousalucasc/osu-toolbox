//! The audio offsets osu! stable keeps in memory: the one of the current
//! beatmap (local) and the one from the settings (global).
//!
//! Patterns and offsets come from tosu (`packages/tosu/src/memory/stable.ts`).

use std::io;

use crate::{read_f64, read_i32, read_ptr, read_string, scan_patterns_below, MemSource, Pattern};

/// Code that uses the current beatmap; the match is a base to read from.
const BASE_CODE: &str = "F8 01 74 04 83 65";
/// Code that uses the config manager. Its address is written 6 bytes in.
const CONFIG_CODE: &str =
    "8D 45 EC 50 8B 0D ?? ?? ?? ?? 8B D7 39 09 E8 ?? ?? ?? ?? 85 C0 74 ?? 8B 4D EC";
const CONFIG_ADDRESS_AFTER: u64 = 6;
/// The base code can match more than once: each match is tried until one
/// leads to a beatmap.
const MOST_BASE_MATCHES: usize = 24;
/// osu! is a 32-bit program, so all of its code is below 4 GB.
const ADDRESS_LIMIT: u64 = 1 << 32;

// Inside the base: the pointer to the object that holds the beatmap.
const BEATMAP_HOLDER_BEFORE_BASE: u64 = 0xC;
// Inside a beatmap.
const LOCAL_OFFSET: u64 = 0x108;
// Inside the config manager (a dictionary of settings).
const CONFIG_TABLE: u64 = 0x8;
const CONFIG_COUNT: u64 = 0x1C;
const MOST_CONFIG_ENTRIES: i32 = 512;
/// Entries are 16 bytes from the table start + 8: the key text, then the
/// bindable that holds the value.
const CONFIG_ENTRIES: u64 = 0x8;
const CONFIG_ENTRY_SIZE: u64 = 0x10;
const CONFIG_ENTRY_VALUE: u64 = 0x4;
const BINDABLE_VALUE: u64 = 0x4;
const OFFSET_KEY: &str = "Offset";
/// Offsets are a few milliseconds; anything wilder is a wrong read.
const MOST_OFFSET_MS: f64 = 10_000.0;

/// Where the offsets can be reached from. They stay the same while osu! is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffsetAddresses {
    bases: Vec<u64>,
    config: u64,
}

impl OffsetAddresses {
    /// Searches osu!'s code. Slow, so once per launch.
    pub fn find(source: &impl MemSource) -> io::Result<Self> {
        let base_code = Pattern::parse(BASE_CODE)?;
        let config_code = Pattern::parse(CONFIG_CODE)?;
        let searches = [(&base_code, MOST_BASE_MATCHES), (&config_code, 1)];
        let [bases, config]: [io::Result<Vec<u64>>; 2] =
            scan_patterns_below(source, &searches, ADDRESS_LIMIT)?
                .try_into()
                .expect("one result per pattern");

        let bases = bases?;
        let config = config?.first().copied();
        match (bases.is_empty(), config) {
            (false, Some(config)) => Ok(Self {
                bases,
                config: config + CONFIG_ADDRESS_AFTER,
            }),
            _ => Err(not_found("offset code not found")),
        }
    }
}

/// The offset of the beatmap that osu! has selected, in milliseconds.
pub fn local_offset(source: &impl MemSource, addresses: &OffsetAddresses) -> io::Result<i32> {
    let mut last_error = not_found("no base address");
    for base in &addresses.bases {
        match local_offset_behind(source, *base) {
            Ok(offset) => return Ok(offset),
            Err(error) => last_error = error,
        }
    }
    Err(last_error)
}

fn local_offset_behind(source: &impl MemSource, base: u64) -> io::Result<i32> {
    let holder = non_null_ptr(source, base - BEATMAP_HOLDER_BEFORE_BASE)?;
    let beatmap = non_null_ptr(source, holder)?;
    read_i32(source, beatmap + LOCAL_OFFSET)
}

/// The offset in osu!'s settings, in milliseconds. osu! keeps it as a double.
pub fn global_offset(source: &impl MemSource, addresses: &OffsetAddresses) -> io::Result<i32> {
    let manager = non_null_ptr(source, non_null_ptr(source, addresses.config)?)?;
    let table = read_ptr(source, manager + CONFIG_TABLE)?;
    let count = read_i32(source, manager + CONFIG_COUNT)?;
    if !(0..=MOST_CONFIG_ENTRIES).contains(&count) {
        return Err(invalid_data("implausible config size"));
    }
    for index in 0..count {
        let entry = table + CONFIG_ENTRIES + index as u64 * CONFIG_ENTRY_SIZE;
        if read_string(source, entry).is_ok_and(|key| key == OFFSET_KEY) {
            return offset_value(source, entry);
        }
    }
    Err(not_found("Offset not found in osu! config"))
}

fn offset_value(source: &impl MemSource, entry: u64) -> io::Result<i32> {
    let bindable = non_null_ptr(source, entry + CONFIG_ENTRY_VALUE)?;
    let value = read_f64(source, bindable + BINDABLE_VALUE)?;
    if !value.is_finite() || value.abs() >= MOST_OFFSET_MS {
        return Err(invalid_data("implausible offset"));
    }
    Ok(value.round() as i32)
}

fn non_null_ptr(source: &impl MemSource, address: u64) -> io::Result<u64> {
    match read_ptr(source, address)? {
        0 => Err(invalid_data("null pointer")),
        pointer => Ok(pointer),
    }
}

fn not_found(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, message)
}

fn invalid_data(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeMemory;
    use crate::Region;

    const CODE_START: u64 = 0x1000;
    const BASE: u64 = 0x1_0000;
    const CONFIG: u64 = 0x5_0000;

    fn addresses(bases: Vec<u64>) -> OffsetAddresses {
        OffsetAddresses {
            bases,
            config: CONFIG,
        }
    }

    fn put_u32(memory: &mut FakeMemory, address: u64, value: u32) {
        memory.write(address, &value.to_le_bytes());
    }

    fn put_string(memory: &mut FakeMemory, field: u64, object: u64, text: &str) {
        let units: Vec<u16> = text.encode_utf16().collect();
        put_u32(memory, field, object as u32);
        put_u32(memory, object + 4, units.len() as u32);
        let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
        memory.write(object + 8, &bytes);
    }

    /// A beatmap reachable from `base`, with only its local offset.
    fn beatmap_behind(memory: &mut FakeMemory, base: u64, object: u32, offset: i32) {
        put_u32(memory, base - 0xC, object - 0x100);
        put_u32(memory, u64::from(object - 0x100), object);
        memory.write(u64::from(object) + 0x108, &offset.to_le_bytes());
    }

    /// The settings: "Volume" first, then "Offset" holding `value`.
    fn config_with_offset(memory: &mut FakeMemory, value: f64) {
        let (manager_ptr, manager, table, binding) = (0x40_0000, 0x41_0000, 0x42_0000, 0x43_0000);
        put_u32(memory, CONFIG, manager_ptr);
        put_u32(memory, u64::from(manager_ptr), manager);
        put_u32(memory, u64::from(manager) + 0x8, table);
        put_u32(memory, u64::from(manager) + 0x1C, 2);
        put_string(memory, u64::from(table) + 0x8, 0x90_0000, "Volume");
        put_string(memory, u64::from(table) + 0x18, 0x90_0200, "Offset");
        put_u32(memory, u64::from(table) + 0x18 + 0x4, binding);
        memory.write(u64::from(binding) + 0x4, &value.to_le_bytes());
    }

    #[test]
    fn reads_the_local_offset() {
        let mut memory = FakeMemory::default();
        beatmap_behind(&mut memory, BASE, 0x31_0000, -15);
        assert_eq!(local_offset(&memory, &addresses(vec![BASE])).unwrap(), -15);
    }

    #[test]
    fn local_offset_tries_each_base_until_one_leads_to_a_beatmap() {
        // The first base match is junk (unmapped); the second one works.
        let mut memory = FakeMemory::default();
        let good = 0x6_0000;
        beatmap_behind(&mut memory, good, 0x31_0000, 4);
        assert_eq!(
            local_offset(&memory, &addresses(vec![BASE, good])).unwrap(),
            4
        );
        assert!(local_offset(&memory, &addresses(vec![BASE])).is_err());
    }

    #[test]
    fn local_offset_without_a_beatmap_is_an_error() {
        let mut memory = FakeMemory::default();
        beatmap_behind(&mut memory, BASE, 0x31_0000, 4);
        put_u32(&mut memory, BASE - 0xC, 0);
        let error = local_offset(&memory, &addresses(vec![BASE])).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn reads_the_global_offset_from_the_settings() {
        let mut memory = FakeMemory::default();
        config_with_offset(&mut memory, -7.4);
        assert_eq!(global_offset(&memory, &addresses(vec![BASE])).unwrap(), -7);
    }

    #[test]
    fn global_offset_rejects_what_cannot_be_an_offset() {
        let mut memory = FakeMemory::default();
        config_with_offset(&mut memory, 1.0e9);
        let error = global_offset(&memory, &addresses(vec![BASE])).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);

        let mut memory = FakeMemory::default();
        config_with_offset(&mut memory, 5.0);
        put_string(&mut memory, 0x42_0000 + 0x18, 0x90_0200, "Other");
        let error = global_offset(&memory, &addresses(vec![BASE])).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);

        put_u32(&mut memory, 0x41_0000 + 0x1C, 100_000);
        let error = global_offset(&memory, &addresses(vec![BASE])).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn finds_both_addresses_from_the_code() {
        let mut code = vec![0x90; 512];
        let put_code = |code: &mut Vec<u8>, at: usize, text: &str| {
            for (i, token) in text.split_whitespace().enumerate() {
                code[at + i] = u8::from_str_radix(token, 16).unwrap_or(0x11);
            }
        };
        put_code(&mut code, 8, BASE_CODE);
        put_code(&mut code, 256, CONFIG_CODE);
        let memory = FakeMemory::default()
            .with_region(Region {
                start: CODE_START,
                end: CODE_START + code.len() as u64,
                readable: true,
                executable: true,
                name: None,
            })
            .with_block(CODE_START, &code);

        let found = OffsetAddresses::find(&memory).unwrap();
        assert_eq!(found.bases, vec![CODE_START + 8]);
        assert_eq!(found.config, CODE_START + 256 + 6);
    }

    #[test]
    fn finding_fails_without_the_code() {
        let memory = FakeMemory::default()
            .with_region(Region {
                start: CODE_START,
                end: CODE_START + 64,
                readable: true,
                executable: true,
                name: None,
            })
            .with_block(CODE_START, &[0x90; 64]);
        let error = OffsetAddresses::find(&memory).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }
}
