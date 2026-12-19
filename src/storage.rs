mod record;
#[cfg(test)]
mod tests;

use record::{encode_record, read_record, Record};
use std::fs::{File, OpenOptions};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"\0\0RKV2\r\n";

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn at_offset(offset: u64, error: io::Error) -> io::Error {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => io::Error::new(
            error.kind(),
            format!("запись по смещению {offset}: {error}"),
        ),
        _ => error,
    }
}

pub struct Journal {
    file: File,
    write_failed: bool,
}

impl Journal {
    fn options() -> OpenOptions {
        let mut options = OpenOptions::new();
        // В Windows режим append не даёт прав на set_len при восстановлении
        options.read(true).write(true);
        #[cfg(not(windows))]
        options.append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options
    }

    pub fn create(path: &Path) -> io::Result<Self> {
        let file = Self::options().create_new(true).open(path)?;
        let mut journal = Self {
            file,
            write_failed: false,
        };
        if let Err(error) = journal.init() {
            let _ = journal.remove_temp(path);
            return Err(error);
        }
        Ok(journal)
    }

    pub fn open(path: &Path) -> io::Result<Self> {
        let file = Self::options().create(true).open(path)?;
        let mut journal = Self {
            file,
            write_failed: false,
        };
        journal.init()?;
        Ok(journal)
    }

    fn init(&mut self) -> io::Result<()> {
        let file = &mut self.file;
        file.try_lock()?;
        if file.metadata()?.len() == 0 {
            if let Err(error) = file.write_all(MAGIC).and_then(|_| file.sync_all()) {
                // Возвращаем исходную нулевую длину, пока держим блокировку
                file.set_len(0)?;
                return Err(error);
            }
        } else {
            let mut magic = [0; 8];
            file.read_exact(&mut magic)?;
            if &magic != MAGIC {
                return Err(invalid("ожидался журнал RKV2"));
            }
        }
        Ok(())
    }

    #[cfg(unix)]
    fn checked_metadata(&self, path: &Path) -> io::Result<std::fs::Metadata> {
        use std::os::unix::fs::MetadataExt;

        let opened = self.file.metadata()?;
        let current = std::fs::symlink_metadata(path)?;
        if opened.dev() != current.dev() || opened.ino() != current.ino() {
            return Err(io::Error::other("файл журнала был заменён"));
        }
        Ok(opened)
    }

    #[cfg(unix)]
    pub fn check_path(&self, path: &Path) -> io::Result<()> {
        use std::os::unix::fs::MetadataExt;

        if self.checked_metadata(path)?.nlink() != 1 {
            return Err(io::Error::other("у журнала несколько жёстких ссылок"));
        }
        Ok(())
    }

    pub fn sync(&mut self) -> io::Result<()> {
        if self.write_failed {
            return Err(io::Error::other("откройте базу заново"));
        }
        self.file
            .sync_all()
            .inspect_err(|_| self.write_failed = true)
    }

    pub fn sync_directory(&mut self, path: &Path) -> io::Result<()> {
        sync_parent(path).inspect_err(|_| self.write_failed = true)
    }

    pub fn remove_temp(self, path: &Path) -> io::Result<()> {
        #[cfg(unix)]
        self.checked_metadata(path)?;
        #[cfg(not(unix))]
        drop(self);
        std::fs::remove_file(path)
    }

    pub fn replay(&mut self, mut apply: impl FnMut(u64, Record)) -> io::Result<()> {
        let end = self.file.metadata()?.len();
        let mut offset = MAGIC.len() as u64;
        self.file.seek(SeekFrom::Start(offset))?;
        let mut reader = BufReader::new(&mut self.file);
        while offset < end {
            match read_record(&mut reader) {
                Ok(record) => apply(offset, record),
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                    return self.recover_tail(offset);
                }
                Err(e) => return Err(at_offset(offset, e)),
            }
            // Файл может быть прочитан с опережением. Берём позицию внутри буфера
            offset = reader.stream_position()?;
        }
        Ok(())
    }

    fn recover_tail(&mut self, offset: u64) -> io::Result<()> {
        self.file.set_len(offset)?;
        self.file.sync_all()?;
        let _ = writeln!(
            io::stderr(),
            "Оборванная запись отброшена, конец журнала на байте {offset}"
        );
        Ok(())
    }

    /// Возвращает смещение начала записи для индекса
    pub fn append(&mut self, key: &str, value: Option<&str>) -> io::Result<u64> {
        let offset = self.append_to_batch(key, value)?;
        self.write_failed = true;
        self.file.sync_data()?;
        self.write_failed = false;
        Ok(offset)
    }

    // Синхронизацию выполняет вызывающий код после одной записи или всей серии
    pub fn append_to_batch(&mut self, key: &str, value: Option<&str>) -> io::Result<u64> {
        if self.write_failed {
            return Err(io::Error::other("после ошибки записи откройте базу заново"));
        }
        let bytes = encode_record(key, value)?;
        // После частичной записи новые данные нельзя дописывать до восстановления
        self.write_failed = true;
        let offset = self.file.seek(SeekFrom::End(0))?;
        self.file.write_all(&bytes)?;
        self.write_failed = false;
        Ok(offset)
    }

    pub fn read_at(&mut self, offset: u64) -> io::Result<Record> {
        self.file.seek(SeekFrom::Start(offset))?;
        read_record(&mut self.file).map_err(|e| at_offset(offset, e))
    }

    pub fn read_value(&mut self, key: &str, offset: u64) -> io::Result<String> {
        let record = self.read_at(offset)?;
        match record.value {
            Some(value) if record.key == key => Ok(value),
            _ => Err(at_offset(
                offset,
                invalid("запись не соответствует индексу"),
            )),
        }
    }
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> io::Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_parent(_path: &Path) -> io::Result<()> {
    Ok(())
}

pub fn create_temp(path: &Path) -> io::Result<(PathBuf, Journal)> {
    // После сбоя PID может повториться. Занятые имена пропускаем
    for attempt in 0..32 {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{}.{attempt}.tmp", std::process::id()));
        let tmp = PathBuf::from(name);
        match Journal::create(&tmp) {
            Ok(journal) => return Ok((tmp, journal)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "все имена временного журнала заняты",
    ))
}
