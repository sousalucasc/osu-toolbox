//! Reads the binary format shared by osu!'s `.db` files.
//!
//! Strings are 0x00 (empty) or 0x0b + ULEB128 length + UTF-8. Numbers are
//! little-endian.

use std::io::{self, ErrorKind};

pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub fn take(&mut self, len: usize) -> io::Result<&'a [u8]> {
        let (head, tail) = self
            .rest
            .split_at_checked(len)
            .ok_or_else(|| invalid("the file ended too early"))?;
        self.rest = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub fn u8(&mut self) -> io::Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    pub fn i32(&mut self) -> io::Result<i32> {
        self.array().map(i32::from_le_bytes)
    }

    pub fn f32(&mut self) -> io::Result<f32> {
        self.array().map(f32::from_le_bytes)
    }

    pub fn f64(&mut self) -> io::Result<f64> {
        self.array().map(f64::from_le_bytes)
    }

    pub fn count(&mut self) -> io::Result<usize> {
        usize::try_from(self.i32()?).map_err(|_| invalid("negative count"))
    }

    pub fn string(&mut self) -> io::Result<String> {
        match self.u8()? {
            0x00 => Ok(String::new()),
            0x0b => {
                let len = self.uleb128()?;
                String::from_utf8(self.take(len)?.to_vec())
                    .map_err(|_| invalid("text is not UTF-8"))
            }
            _ => Err(invalid("unknown string marker")),
        }
    }

    /// Goes past a string without building it.
    pub fn skip_string(&mut self) -> io::Result<()> {
        match self.u8()? {
            0x00 => Ok(()),
            0x0b => {
                let len = self.uleb128()?;
                self.take(len)?;
                Ok(())
            }
            _ => Err(invalid("unknown string marker")),
        }
    }

    fn uleb128(&mut self) -> io::Result<usize> {
        let mut value = 0usize;
        // 4 bytes already allow 256 MB, far beyond any real string.
        for shift in [0, 7, 14, 21] {
            let byte = self.u8()?;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(invalid("invalid string length"))
    }
}

pub fn invalid(message: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}
