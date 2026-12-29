//! Reads and changes a skin.ini, keeping what it does not change as it was.

use super::color;

/// What a skin without a skin.ini is given. osu! takes such a skin as one of
/// the latest version.
pub const DEFAULT: &str = "[General]\r\nVersion: latest\r\n";

/// How a skin.ini is written, to write it back the same way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Utf8,
    /// Not UTF-8: each byte is taken as one character, so it can be put back.
    SingleByte,
    Utf16LittleEndian,
    Utf16BigEndian,
}

pub fn decode(bytes: &[u8]) -> (String, Encoding) {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units = bytes.as_chunks().0.iter().map(|pair| unit(*pair));
        let decoded = char::decode_utf16(units);
        decoded
            .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    };
    match bytes {
        [0xFF, 0xFE, ..] => (utf16(u16::from_le_bytes), Encoding::Utf16LittleEndian),
        [0xFE, 0xFF, ..] => (utf16(u16::from_be_bytes), Encoding::Utf16BigEndian),
        _ => match std::str::from_utf8(bytes) {
            Ok(text) => (text.to_owned(), Encoding::Utf8),
            Err(_) => {
                let text = bytes.iter().map(|byte| char::from(*byte)).collect();
                (text, Encoding::SingleByte)
            }
        },
    }
}

pub fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::SingleByte => {
            let mut bytes = Vec::with_capacity(text.len());
            for c in text.chars() {
                match u8::try_from(c) {
                    Ok(byte) => bytes.push(byte),
                    // Only a value brought from another skin can be this.
                    Err(_) => bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
                }
            }
            bytes
        }
        Encoding::Utf16LittleEndian => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        Encoding::Utf16BigEndian => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
    }
}

/// The key and value of a line, if it sets one.
fn entry(line: &str) -> Option<(&str, &str)> {
    let line = without_mark(line);
    if line.starts_with("//") {
        return None;
    }
    let (key, value) = line.split_once(':')?;
    let value = value.split("//").next().unwrap_or("").trim();
    Some((key.trim(), value))
}

/// A line without the spaces around it and the byte order mark of a first line.
fn without_mark(line: &str) -> &str {
    line.trim_start_matches('\u{feff}').trim()
}

/// The keys with a value outside the [Mania] sections, which repeat.
pub fn settings(ini: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut mania = false;
    ini.lines().filter_map(move |line| {
        let header = without_mark(line);
        if header.starts_with('[') {
            mania = header.eq_ignore_ascii_case("[mania]");
            return None;
        }
        if mania {
            return None;
        }
        entry(line).filter(|(_, value)| !value.is_empty())
    })
}

/// First match for the key outside the [Mania] sections.
pub fn get<'a>(ini: &'a str, key: &str) -> Option<&'a str> {
    let mut settings = settings(ini);
    settings.find_map(|(k, value)| k.eq_ignore_ascii_case(key).then_some(value))
}

/// The section a key goes in.
fn section_of(key: &str) -> &'static str {
    if color::is_color_key(key) {
        "[Colours]"
    } else if key.ends_with("Prefix") || key.ends_with("Overlap") {
        "[Fonts]"
    } else {
        "[General]"
    }
}

/// Replaces the key, or removes it if `value` is `None` so the default applies.
pub fn set(ini: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut mania = false;
    for line in ini.lines() {
        let header = without_mark(line);
        if header.starts_with('[') {
            mania = header.eq_ignore_ascii_case("[mania]");
        }
        let same = entry(line).is_some_and(|(k, _)| k.eq_ignore_ascii_case(key));
        if mania || !same {
            lines.push(line.to_owned());
        }
    }
    if let Some(value) = value {
        let section = section_of(key);
        let entry = format!("{key}: {value}");
        match lines
            .iter()
            .position(|line| without_mark(line).eq_ignore_ascii_case(section))
        {
            Some(ix) => lines.insert(ix + 1, entry),
            None => {
                // Adding it at the end is fine: each section has its own header.
                lines.push(section.to_owned());
                lines.push(entry);
            }
        }
    }
    lines.join("\r\n") + "\r\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_encoding_is_written_back_as_it_was_read() {
        let files: [&[u8]; 4] = [
            "[General]\nName: café\n".as_bytes(),
            b"Name: caf\xe9 \x96\n",
            b"\xff\xfeN\0:\0\xe9\0",
            b"\xfe\xff\0N\0:\0\xe9",
        ];
        for bytes in files {
            let (text, encoding) = decode(bytes);
            assert_eq!(encode(&text, encoding), bytes, "{encoding:?}");
        }
    }
}
