mod common;
use common::with_file;
use rust_kv_database::Database;
use std::{fs, io};

#[test]
fn latest_value_survives_restart() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("city", "Москва")?;
        db.set("age", "20")?;
        db.set("city", "Казань")?;
        assert_eq!(db.keys(), ["age", "city"]);
        drop(db);
        let mut db = Database::open(path)?;
        assert_eq!(db.get("city")?.as_deref(), Some("Казань"));
        assert_eq!(db.get("age")?.as_deref(), Some("20"));
        Ok(())
    })
}

#[test]
fn delete_and_reinsert() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "old")?;
        assert!(db.delete("x")?);
        assert!(!db.delete("x")?);
        drop(db);
        let mut db = Database::open(path)?;
        assert!(db.keys().is_empty());
        assert_eq!(db.get("x")?, None);
        db.set("x", "")?;
        drop(db);
        assert_eq!(Database::open(path)?.get("x")?.as_deref(), Some(""));
        Ok(())
    })
}

#[test]
fn rejected_write_preserves_index() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        assert!(Database::open(path).is_err());
        db.set("x", "old")?;
        assert!(db.set("x", &"a".repeat(1024 * 1024 + 1)).is_err());
        assert_eq!(db.get("x")?.as_deref(), Some("old"));
        db.set("x", "new")
    })
}

#[test]
fn byte_limits_include_multibyte_strings() -> io::Result<()> {
    with_file(|path| {
        let key = "я".repeat(32767) + "x";
        let value = "ы".repeat(512 * 1024);
        let mut db = Database::open(path)?;
        db.set(&key, &value)?;
        let before = fs::metadata(path)?.len();
        for error in [
            db.set("", "v").unwrap_err(),
            db.set(&format!("{key}x"), "v").unwrap_err(),
            db.set(&key, &format!("{value}x")).unwrap_err(),
        ] {
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        }
        assert_eq!(fs::metadata(path)?.len(), before);
        db.compact()?;
        drop(db);
        assert_eq!(Database::open(path)?.get(&key)?, Some(value));
        Ok(())
    })
}

#[test]
fn index_matches_reference_after_repeated_rewrites() -> io::Result<()> {
    use std::collections::BTreeMap;

    fn check(db: &mut Database, expected: &BTreeMap<String, String>) -> io::Result<()> {
        let keys: Vec<_> = expected.keys().map(String::as_str).collect();
        assert_eq!(db.keys(), keys);
        for (key, value) in expected {
            assert_eq!(db.get(key)?.as_ref(), Some(value));
        }
        Ok(())
    }

    with_file(|path| {
        let mut db = Database::open(path)?;
        let mut expected = BTreeMap::new();
        for round in 0..6 {
            for i in 0..32 {
                let key = format!("ключ-{i}");
                if (i + round) % 4 == 0 {
                    assert_eq!(db.delete(&key)?, expected.remove(&key).is_some());
                } else {
                    let value = "ё".repeat((i * 13 + round * 7) % 31);
                    db.set(&key, &value)?;
                    expected.insert(key, value);
                }
            }

            // Порядок обхода HashMap и смещения после каждой перезаписи могут меняться
            db.compact()?;
            check(&mut db, &expected)?;
            drop(db);
            db = Database::open(path)?;
            check(&mut db, &expected)?;
        }
        Ok(())
    })
}

#[cfg(unix)]
#[test]
fn truncated_open_journal_rejects_append() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("a", "old")?;
        fs::OpenOptions::new().write(true).open(path)?.set_len(8)?;
        assert!(db.set("b", "new").is_err());
        assert!(db.delete("a").is_err());
        assert_eq!(db.keys(), ["a"]);
        assert_eq!(fs::metadata(path)?.len(), 8);
        Ok(())
    })
}

#[cfg(unix)]
#[test]
fn compact_preserves_unexpected_tail() -> io::Result<()> {
    use std::io::Write;

    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("a", "old")?;
        fs::OpenOptions::new()
            .append(true)
            .open(path)?
            .write_all(b"REC")?;
        let before = fs::read(path)?;
        assert!(db.stats().is_err());
        assert!(db.compact().is_err());
        assert!(db.export(path.with_extension("rks")).is_err());
        assert_eq!(fs::read(path)?, before);
        drop(db);
        let mut db = Database::open(path)?;
        db.set("b", "new")?;
        assert_eq!(db.stats()?.records, 2);
        Ok(())
    })
}
