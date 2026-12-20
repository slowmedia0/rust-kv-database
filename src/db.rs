use crate::storage::{create_temp, snapshot, Journal};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

struct Import {
    file: fs::File,
    validate: fn(&str, &str) -> io::Result<()>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Stats {
    pub keys: usize,
    pub records: u64,
    pub bytes: u64,
}

/// Открытый журнал и индекс смещений последних значений ключей
pub struct Database {
    records: u64,
    path: PathBuf,
    journal: Journal,
    index: HashMap<String, u64>,
}

impl Database {
    /// Открывает или создаёт базу и восстанавливает индекс по журналу
    /// Незавершённая последняя запись отбрасывается при отсутствии признаков порчи
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let mut journal = Journal::open(path.as_ref())?;
        let path = path.as_ref().canonicalize()?;
        // Повторяем синхронизацию, если предыдущий запуск прервался после rename
        journal.sync_directory(&path)?;
        let mut index = HashMap::new();
        let mut records = 0;
        // Последняя запись определяет состояние ключа
        journal.replay(|offset, record| {
            records += 1;
            if record.value.is_some() {
                index.insert(record.key, offset);
            } else {
                index.remove(&record.key);
            }
        })?;
        Ok(Self {
            records,
            path,
            journal,
            index,
        })
    }

    fn append(&mut self, key: &str, value: Option<&str>) -> io::Result<u64> {
        // После замены файла дескриптор по-прежнему указывает на старый журнал
        self.journal.checked_size(&self.path)?;
        let offset = self.journal.append(key, value)?;
        self.records += 1;
        Ok(offset)
    }

    /// Записывает UTF-8 значение и обновляет индекс после синхронизации файла
    /// Ключ занимает от 1 до 65 535 байт, значение — до 1 МиБ
    pub fn set(&mut self, key: &str, value: &str) -> io::Result<()> {
        let offset = self.append(key, Some(value))?;
        self.index.insert(key.to_owned(), offset);
        Ok(())
    }

    /// Читает значение по смещению и проверяет CRC32. Для отсутствующего ключа возвращает `Ok(None)`
    pub fn get(&mut self, key: &str) -> io::Result<Option<String>> {
        let Some(&offset) = self.index.get(key) else {
            return Ok(None);
        };
        let value = self.journal.read_value(key, offset)?;
        Ok(Some(value))
    }

    /// Удаляет существующий ключ. Возвращает `false`, если ключа уже нет
    pub fn delete(&mut self, key: &str) -> io::Result<bool> {
        if !self.index.contains_key(key) {
            return Ok(false);
        }
        self.append(key, None)?;
        self.index.remove(key);
        Ok(true)
    }

    /// Возвращает актуальные ключи в лексикографическом порядке
    pub fn keys(&self) -> Vec<&str> {
        let mut keys: Vec<_> = self.index.keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys
    }

    /// В число записей входят старые значения и метки удаления
    pub fn stats(&self) -> io::Result<Stats> {
        Ok(Stats {
            keys: self.index.len(),
            records: self.records,
            bytes: self.journal.checked_size(&self.path)?,
        })
    }

    /// Перезаписывает журнал, оставляя только последние значения
    /// При ошибке синхронизации каталога новый файл уже мог заменить старый
    pub fn compact(&mut self) -> io::Result<()> {
        self.rebuild(None)
    }

    /// Сохраняет актуальные пары в новый файл
    pub fn export(&mut self, path: impl AsRef<Path>) -> io::Result<()> {
        self.journal.checked_size(&self.path)?;
        snapshot::write(path.as_ref(), &self.index, &mut self.journal)
    }

    /// Ключи из снимка заменяют одноимённые ключи базы
    pub fn import(&mut self, path: impl AsRef<Path>) -> io::Result<()> {
        self.import_checked(path, |_, _| Ok(()))
    }

    /// Ошибка проверки любой пары отменяет весь импорт
    pub fn import_checked(
        &mut self,
        path: impl AsRef<Path>,
        validate: fn(&str, &str) -> io::Result<()>,
    ) -> io::Result<()> {
        let path = path.as_ref();
        // Открытие FIFO на чтение может заблокировать процесс до появления писателя
        if !fs::metadata(path)?.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ожидался обычный файл снимка",
            ));
        }
        self.rebuild(Some(Import {
            file: fs::File::open(path)?,
            validate,
        }))
    }

    fn rebuild(&mut self, source: Option<Import>) -> io::Result<()> {
        self.journal.checked_size(&self.path)?;
        self.journal.sync()?;
        let (tmp, mut next) = create_temp(&self.path)?;
        match self.replace_journal(&mut next, &tmp, source) {
            Ok(index) => {
                self.journal = next;
                self.records = index.len() as u64;
                self.index = index;
                // После rename даже при ошибке синхронизации нужны уже новые смещения
                self.journal.sync_directory(&self.path)?;
                Ok(())
            }
            Err(error) => {
                let _ = next.remove_temp(&tmp);
                Err(error)
            }
        }
    }

    fn replace_journal(
        &mut self,
        next: &mut Journal,
        tmp: &Path,
        source: Option<Import>,
    ) -> io::Result<HashMap<String, u64>> {
        let mut index = HashMap::new();
        if let Some(Import { file, validate }) = source {
            snapshot::read(file, |key, value| {
                validate(&key, &value)?;
                let pos = next.append_to_batch(&key, Some(&value))?;
                index.insert(key, pos);
                Ok(())
            })?;
        }
        for (key, &offset) in &self.index {
            // Проверяем CRC даже у ключей, заменяемых при импорте
            let value = self.journal.read_value(key, offset)?;
            if index.contains_key(key) {
                continue;
            }
            let pos = next.append_to_batch(key, Some(&value))?;
            index.insert(key.clone(), pos);
        }
        next.sync()?;
        // Блокировка привязана к открытому файлу, а rename работает с именами
        #[cfg(unix)]
        {
            next.check_path(tmp)?;
            self.journal.check_path(&self.path)?;
        }
        self.journal.checked_size(&self.path)?;
        fs::rename(tmp, &self.path)?;
        Ok(index)
    }
}
