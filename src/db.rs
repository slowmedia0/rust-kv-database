use crate::storage::Journal;
use std::collections::HashMap;
use std::io;
use std::path::Path;

/// Открытый журнал и индекс смещений последних значений ключей
pub struct Database {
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
        // Последняя запись определяет состояние ключа
        journal.replay(|offset, record| {
            if record.value.is_some() {
                index.insert(record.key, offset);
            } else {
                index.remove(&record.key);
            }
        })?;
        Ok(Self { journal, index })
    }

    /// Записывает UTF-8 значение и обновляет индекс после синхронизации файла
    /// Ключ занимает от 1 до 65 535 байт, значение — до 1 МиБ
    pub fn set(&mut self, key: &str, value: &str) -> io::Result<()> {
        let offset = self.journal.append(key, Some(value))?;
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
        self.journal.append(key, None)?;
        self.index.remove(key);
        Ok(true)
    }

    /// Возвращает актуальные ключи в лексикографическом порядке
    pub fn keys(&self) -> Vec<&str> {
        let mut keys: Vec<_> = self.index.keys().map(String::as_str).collect();
        keys.sort_unstable();
        keys
    }
}
