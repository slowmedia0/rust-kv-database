mod common;

use rust_kv_database::Database;
use std::{fs, io};

#[test]
fn merge_keeps_local_keys_and_replaces_conflicts() -> io::Result<()> {
    common::with_file(|path| {
        let copy = path.with_extension("rks");
        let mut db = Database::open(path)?;
        db.set("a", "old")?;
        db.set("a", "")?;
        db.set("город", "Нижний Новгород\n")?;
        db.export(&copy)?;
        let original = fs::read(&copy)?;
        db.delete("город")?;
        db.set("a", "local")?;
        db.set("b", "keep")?;
        assert!(db.export(&copy).is_err());
        assert_eq!(fs::read(&copy)?, original);
        assert!(db.export(path).is_err());
        assert!(db.import(path).is_err());
        db.import(&copy)?;
        drop(db);
        let mut db = Database::open(path)?;
        assert_eq!(db.stats()?.records, 3);
        assert_eq!(db.get("a")?.as_deref(), Some(""));
        assert_eq!(db.get("b")?.as_deref(), Some("keep"));
        assert_eq!(db.get("город")?.as_deref(), Some("Нижний Новгород\n"));
        fs::remove_file(copy)
    })
}

#[test]
fn invalid_snapshot_leaves_journal_unchanged() -> io::Result<()> {
    common::with_file(|path| {
        let copy = path.with_extension("rks");
        let mut db = Database::open(path)?;
        db.set("a", "one")?;
        db.set("b", "two")?;
        db.export(&copy)?;
        let original = fs::read(&copy)?;
        db.set("a", "keep")?;
        let before = fs::read(path)?;
        for cut in [0, 15, 16, 38, original.len() - 1] {
            fs::write(&copy, &original[..cut])?;
            assert!(db.import(&copy).is_err());
        }
        let mut extra = original.clone();
        extra.push(0);
        let mut duplicate = original.clone();
        duplicate[38..].copy_from_slice(&original[16..38]);
        let mut bad = original;
        bad[54] ^= 1;
        for data in [extra, duplicate, bad] {
            fs::write(&copy, data)?;
            assert!(db.import(&copy).is_err());
            assert_eq!(fs::read(path)?, before);
            assert_eq!(db.get("a")?.as_deref(), Some("keep"));
        }
        db.set("c", "ok")?;
        fs::remove_file(copy)
    })
}

#[cfg(unix)]
#[test]
fn import_does_not_hide_corruption_of_overwritten_key() -> io::Result<()> {
    common::with_file(|path| {
        let copy = path.with_extension("rks");
        let mut db = Database::open(path)?;
        db.set("a", "old")?;
        db.export(&copy)?;
        db.set("a", "new")?;
        let mut damaged = fs::read(path)?;
        *damaged.last_mut().unwrap() ^= 1;
        fs::write(path, &damaged)?;
        assert!(db.import(&copy).is_err());
        assert_eq!(fs::read(path)?, damaged);
        fs::remove_file(copy)
    })
}

#[cfg(unix)]
#[test]
fn journal_and_import_reject_fifo() -> io::Result<()> {
    common::with_file(|path| {
        let pipe = path.with_extension("fifo");
        assert!(std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()?
            .success());
        let mut db = Database::open(path)?;
        assert!(Database::open(&pipe).is_err());
        let error = db.import(&pipe).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        fs::remove_file(pipe)?;
        db.set("a", "ok")
    })
}
