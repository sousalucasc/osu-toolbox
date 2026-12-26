//! Leitor do `collection.db` do osu! stable. Só lê, nunca escreve.
//!
//! Formato: i32 versão, i32 quantidade de coleções e, para cada uma, o nome,
//! i32 quantidade de mapas e o MD5 de cada mapa. Textos são 0x00 (vazio) ou
//! 0x0b + tamanho em ULEB128 + UTF-8. Inteiros são little-endian.

use std::io::{self, ErrorKind};
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub name: String,
    pub beatmap_md5s: Vec<String>,
}

/// Lê as coleções. Se o arquivo não existe, o jogador ainda não criou nenhuma.
pub fn read(path: &Path) -> io::Result<Vec<Collection>> {
    match std::fs::read(path) {
        Ok(bytes) => parse(&bytes),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
    }
}

fn parse(bytes: &[u8]) -> io::Result<Vec<Collection>> {
    let mut reader = Reader { rest: bytes };
    let _version = reader.i32()?;
    let count = reader.count()?;

    // Sem reservar memória pelo `count`: num arquivo corrompido ele pode ser enorme.
    let mut collections = Vec::new();
    for _ in 0..count {
        let name = reader.string()?;
        let maps = reader.count()?;
        let beatmap_md5s = (0..maps)
            .map(|_| reader.string())
            .collect::<io::Result<_>>()?;
        collections.push(Collection { name, beatmap_md5s });
    }
    Ok(collections)
}

struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> io::Result<&'a [u8]> {
        let (head, tail) = self
            .rest
            .split_at_checked(len)
            .ok_or_else(|| invalid("arquivo terminou antes do esperado"))?;
        self.rest = tail;
        Ok(head)
    }

    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn i32(&mut self) -> io::Result<i32> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn count(&mut self) -> io::Result<usize> {
        usize::try_from(self.i32()?).map_err(|_| invalid("quantidade negativa"))
    }

    fn string(&mut self) -> io::Result<String> {
        match self.u8()? {
            0x00 => Ok(String::new()),
            0x0b => {
                let len = self.uleb128()?;
                String::from_utf8(self.take(len)?.to_vec())
                    .map_err(|_| invalid("texto não é UTF-8"))
            }
            _ => Err(invalid("marcador de texto desconhecido")),
        }
    }

    fn uleb128(&mut self) -> io::Result<usize> {
        let mut value = 0usize;
        // 4 bytes já dão 256 MB, muito além de qualquer texto real.
        for shift in [0, 7, 14, 21] {
            let byte = self.u8()?;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(invalid("tamanho de texto inválido"))
    }
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn osu_string(s: &str) -> Vec<u8> {
        let mut out = vec![0x0b];
        let mut len = s.len();
        while len >= 0x80 {
            out.push((len as u8 & 0x7f) | 0x80);
            len >>= 7;
        }
        out.push(len as u8);
        out.extend_from_slice(s.as_bytes());
        out
    }

    fn sample(name: &str) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend(20240101i32.to_le_bytes());
        data.extend(2i32.to_le_bytes());
        data.extend(osu_string(name));
        data.extend(2i32.to_le_bytes());
        data.extend(osu_string("aaaa"));
        data.extend(osu_string("bbbb"));
        data.push(0x00);
        data.extend(0i32.to_le_bytes());
        data
    }

    #[test]
    fn parses_collections() {
        // Mais de 127 bytes, para o tamanho ocupar dois bytes, e fora do ASCII.
        let name = "◕ᴗ◕✿ ".repeat(20);
        let collections = parse(&sample(&name)).unwrap();
        assert_eq!(collections.len(), 2);
        assert_eq!(collections[0].name, name);
        assert_eq!(collections[0].beatmap_md5s, ["aaaa", "bbbb"]);
        assert_eq!(collections[1].name, "");
        assert!(collections[1].beatmap_md5s.is_empty());
    }

    #[test]
    fn rejects_file_truncated_at_any_point() {
        let data = sample("Farm");
        for len in 0..data.len() {
            assert!(parse(&data[..len]).is_err(), "aceitou {len} bytes");
        }
    }

    #[test]
    fn missing_file_means_no_collections() {
        assert!(read(Path::new("nao-existe.db")).unwrap().is_empty());
    }
}
