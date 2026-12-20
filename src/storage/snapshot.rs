use super::record::{encode_record, read_record};
use super::{create_near, invalid, sync_parent, Journal};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::Path;

const MAGIC: &[u8; 4] = b"RKS1";

pub(crate) fn write(
    path: &Path,
    index: &HashMap<String, u64>,
    journal: &mut Journal,
) -> io::Result<()> {
    // Не копируем всю базу, если имя уже занято. Гонку при публикации закрывает hard_link
    match fs::symlink_metadata(path) {
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let (tmp, mut file) = create_near(path, |name| {
        let mut options = OpenOptions::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.write(true).create_new(true).open(name)
    })?;
    let result = write_pairs(&mut file, index, journal);
    drop(file);
    // hard_link публикует готовый снимок, только если имя свободно
    let published = result.and_then(|_| fs::hard_link(&tmp, path));
    let cleanup = fs::remove_file(tmp);
    published?;
    cleanup?;
    sync_parent(path)
}

fn write_pairs(
    file: &mut File,
    index: &HashMap<String, u64>,
    journal: &mut Journal,
) -> io::Result<()> {
    let count = (index.len() as u64).to_le_bytes();
    file.write_all(MAGIC)?;
    file.write_all(&count)?;
    file.write_all(&crc32fast::hash(&count).to_le_bytes())?;
    let mut keys: Vec<_> = index.keys().collect();
    keys.sort_unstable();
    for key in keys {
        let value = journal.read_value(key, index[key])?;
        file.write_all(&encode_record(key, Some(&value))?)?;
    }
    file.sync_all()
}

pub(crate) fn read(
    file: File,
    mut apply: impl FnMut(String, String) -> io::Result<()>,
) -> io::Result<()> {
    if !file.metadata()?.is_file() {
        return Err(invalid("ожидался обычный файл снимка"));
    }
    let mut reader = BufReader::new(file);
    let mut header = [0; 16];
    reader.read_exact(&mut header)?;
    if &header[..4] != MAGIC || header[12..] != crc32fast::hash(&header[4..12]).to_le_bytes() {
        return Err(invalid("неверный заголовок снимка"));
    }
    let mut count = [0; 8];
    count.copy_from_slice(&header[4..12]);
    let count = u64::from_le_bytes(count);
    let mut previous = String::new();
    for _ in 0..count {
        let record = read_record(&mut reader)?;
        if record.key <= previous {
            return Err(invalid("нарушен порядок ключей в снимке"));
        }
        let value = record
            .value
            .ok_or_else(|| invalid("метка удаления в снимке"))?;
        previous.clone_from(&record.key);
        apply(record.key, value)?;
    }
    if !reader.fill_buf()?.is_empty() {
        return Err(invalid("лишние данные в конце снимка"));
    }
    Ok(())
}
