use super::invalid;
use crate::MAX_VALUE;
use std::io::{self, Read};

const MARKER: &[u8; 4] = b"REC2";
// Нулевая длина уже занята пустой строкой
const DELETED: u32 = u32::MAX;

#[derive(Debug, PartialEq)]
pub(crate) struct Record {
    pub key: String,
    pub value: Option<String>,
}

// read_exact при обрыве не сообщает, сколько байтов успело прийти
fn read_prefix(reader: &mut impl Read, bytes: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < bytes.len() {
        match reader.read(&mut bytes[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn expect_bytes(
    reader: &mut impl Read,
    expected: &[u8; 4],
    mismatch: &'static str,
) -> io::Result<()> {
    let mut actual = [0; 4];
    let filled = read_prefix(reader, &mut actual)?;
    if actual[..filled] != expected[..filled] {
        return Err(invalid(mismatch));
    }
    if filled < actual.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

pub(super) fn encode_record(key: &str, value: Option<&str>) -> io::Result<Vec<u8>> {
    if key.is_empty() || key.len() > u16::MAX as usize || value.is_some_and(|v| v.len() > MAX_VALUE)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "недопустимая длина ключа или значения",
        ));
    }
    let value_len = value.map_or(DELETED, |v| v.len() as u32);
    let mut bytes = record_header(key.len() as u16, value_len).to_vec();
    bytes.extend_from_slice(&crc32fast::hash(&bytes).to_le_bytes());
    bytes.extend_from_slice(key.as_bytes());
    if let Some(v) = value {
        bytes.extend_from_slice(v.as_bytes());
    }
    bytes.extend_from_slice(&crc32fast::hash(&bytes).to_le_bytes());
    Ok(bytes)
}

fn record_header(key_len: u16, value_len: u32) -> [u8; 10] {
    let mut header = [0; 10];
    header[..4].copy_from_slice(MARKER);
    header[4..6].copy_from_slice(&key_len.to_le_bytes());
    header[6..10].copy_from_slice(&value_len.to_le_bytes());
    header
}

pub(super) fn read_record(reader: &mut impl Read) -> io::Result<Record> {
    expect_bytes(reader, MARKER, "неверная метка записи")?;
    let (key_len, value_len) = read_lengths(reader)?;
    let header = record_header(key_len, value_len);
    // Проверяем CRC длин до выделения памяти под ключ и значение
    let checksum = crc32fast::hash(&header).to_le_bytes();
    expect_bytes(reader, &checksum, "неверная CRC32 заголовка")?;
    let record = read_body(reader, key_len, value_len)?;
    let mut crc = crc32fast::Hasher::new();
    crc.update(&header);
    crc.update(&checksum);
    crc.update(record.key.as_bytes());
    if let Some(v) = &record.value {
        crc.update(v.as_bytes());
    }
    expect_bytes(
        reader,
        &crc.finalize().to_le_bytes(),
        "неверная CRC32 записи",
    )?;
    Ok(record)
}

fn read_lengths(reader: &mut impl Read) -> io::Result<(u16, u32)> {
    let mut key_size = [0; 2];
    reader.read_exact(&mut key_size)?;
    let key_len = u16::from_le_bytes(key_size);
    if key_len == 0 {
        return Err(invalid("пустой ключ"));
    }
    let mut value_size = [0; 4];
    let filled = read_prefix(reader, &mut value_size)?;
    let value_len = u32::from_le_bytes(value_size);
    if filled < value_size.len() {
        // В little-endian недостающие старшие байты могут только увеличить длину
        let possible_delete = value_size[..filled].iter().all(|&b| b == 0xff);
        if !possible_delete && value_len as usize > MAX_VALUE {
            return Err(invalid("недопустимая длина значения"));
        }
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    if value_len != DELETED && value_len as usize > MAX_VALUE {
        return Err(invalid("недопустимая длина значения"));
    }
    Ok((key_len, value_len))
}

fn read_body(reader: &mut impl Read, key_len: u16, value_len: u32) -> io::Result<Record> {
    let key = read_string(reader, key_len as usize)?;
    let value = if value_len == DELETED {
        None
    } else {
        Some(read_string(reader, value_len as usize)?)
    };
    Ok(Record { key, value })
}

fn read_string(reader: &mut impl Read, len: usize) -> io::Result<String> {
    let mut bytes = Vec::with_capacity(len);
    reader.take(len as u64).read_to_end(&mut bytes)?;
    if bytes.len() < len {
        // Обрыв внутри многобайтного символа допустим, неверный байт до него — нет
        if let Err(error) = std::str::from_utf8(&bytes) {
            let start = error.valid_up_to();
            let width = bytes[start].leading_ones() as usize;
            if error.error_len().is_some() || start + width > len {
                return Err(invalid("повреждён UTF-8 в записи"));
            }
        }
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    String::from_utf8(bytes).map_err(|_| invalid("повреждён UTF-8 в записи"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_read_preserves_prefix() -> io::Result<()> {
        struct InterruptedOnce(u8);

        impl Read for InterruptedOnce {
            fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
                if bytes.is_empty() || self.0 == 5 {
                    return Ok(0);
                }
                self.0 += 1;
                if self.0 == 2 {
                    return Err(io::ErrorKind::Interrupted.into());
                }
                bytes[0] = self.0;
                Ok(1)
            }
        }

        let mut bytes = [0; 4];
        assert_eq!(read_prefix(&mut InterruptedOnce(0), &mut bytes)?, 4);
        assert_eq!(bytes, [1, 3, 4, 5]);
        Ok(())
    }
}
