mod common;
use common::with_file;
use rust_kv_database::Database;
use std::{fs, io};

#[test]
fn compact_and_restart() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("a", "old")?;
        db.set("b", "")?;
        db.set("a", "new")?;
        db.set("c", "gone")?;
        db.delete("c")?;
        let before = fs::metadata(path)?.len();
        db.compact()?;
        assert!(fs::metadata(path)?.len() < before);
        assert!(Database::open(path).is_err());
        assert_eq!(db.get("b")?.as_deref(), Some(""));
        db.set("d", "after")?;
        drop(db);
        let mut db = Database::open(path)?;
        assert_eq!(db.keys(), ["a", "b", "d"]);
        assert_eq!(db.get("a")?.as_deref(), Some("new"));
        assert_eq!(db.get("d")?.as_deref(), Some("after"));
        Ok(())
    })
}

#[test]
fn compact_empty_database() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "old")?;
        db.delete("x")?;
        db.compact()?;
        assert_eq!(fs::metadata(path)?.len(), 8);
        drop(db);
        assert!(Database::open(path)?.keys().is_empty());
        Ok(())
    })
}

#[test]
fn failed_compaction_keeps_file_and_index() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "ok")?;
        drop(db);
        let before = fs::read(path)?;
        let mut db = Database::open(path)?;
        let temp = |n| path.with_extension(format!("kv.{}.{n}.tmp", std::process::id()));
        for i in 0..32 {
            fs::write(temp(i), "occupied")?;
        }
        assert!(db.compact().is_err());
        assert_eq!(db.get("x")?.as_deref(), Some("ok"));
        drop(db);
        assert_eq!(fs::read(path)?, before);
        for i in 0..32 {
            assert_eq!(fs::read(temp(i))?, b"occupied");
            fs::remove_file(temp(i))?;
        }
        Database::open(path)?.compact()
    })
}

// В Windows блокировка журнала запрещает второму дескриптору изменить CRC
#[cfg(not(windows))]
#[test]
fn compact_refuses_corrupt_live_record() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("a", "intact")?;
        db.set("b", "damaged")?;
        // Имитируем изменение последнего байта CRC после построения индекса
        let mut damaged = fs::read(path)?;
        *damaged.last_mut().unwrap() ^= 1;
        fs::write(path, &damaged)?;

        for error in [db.compact().unwrap_err(), db.get("b").unwrap_err()] {
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert!(error.to_string().contains("смещению 33"));
        }
        assert!(db.set("c", "next").is_err());
        assert!(db.delete("a").is_err());
        assert_eq!(fs::read(path)?, damaged);
        assert_eq!(db.get("a")?.as_deref(), Some("intact"));
        assert_eq!(fs::read_dir(path.parent().unwrap())?.count(), 1);
        Ok(())
    })
}

#[cfg(unix)]
#[test]
fn compact_preserves_replacement_file() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "old")?;
        let moved = path.with_extension("moved");
        fs::rename(path, &moved)?;
        fs::write(path, b"other file")?;
        let before = fs::read(&moved)?;
        assert!(db.set("x", "lost").is_err());
        assert!(db.delete("x").is_err());
        assert_eq!(fs::read(&moved)?, before);

        assert!(db.compact().is_err());
        assert_eq!(fs::read(path)?, b"other file");
        assert_eq!(db.get("x")?.as_deref(), Some("old"));
        drop(db);
        fs::remove_file(moved)
    })
}

#[cfg(unix)]
#[test]
fn compact_does_not_split_hard_links() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "first")?;
        let alias = path.with_extension("alias");
        fs::hard_link(path, &alias)?;
        assert!(db.compact().is_err());
        db.set("x", "second")?;
        assert_eq!(fs::read(path)?, fs::read(&alias)?);
        fs::remove_file(alias)?;
        db.compact()
    })
}

#[cfg(unix)]
#[test]
fn compact_keeps_private_journal_private() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;

    with_file(|path| {
        let mut db = Database::open(path)?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
        db.set("key", "value")?;
        db.compact()?;
        assert_eq!(fs::metadata(path)?.permissions().mode() & 0o077, 0);
        Ok(())
    })
}

#[cfg(windows)]
#[test]
fn windows_blocks_external_write_until_close() -> io::Result<()> {
    use std::io::Write;

    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("a", "intact")?;
        let mut other = fs::OpenOptions::new().write(true).open(path)?;
        let error = other.write_all(b"\0").unwrap_err();
        assert_eq!(error.raw_os_error(), Some(33)); // ERROR_LOCK_VIOLATION
        assert_eq!(db.get("a")?.as_deref(), Some("intact"));
        drop(db);
        other.write_all(b"\0")
    })
}

#[test]
fn compact_skips_interrupted_copy() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "old")?;
        db.set("x", "new")?;
        drop(db);
        let stale = path.with_extension(format!("kv.{}.0.tmp", std::process::id()));
        let partial = &fs::read(path)?[..12];
        fs::write(&stale, partial)?;
        Database::open(path)?.compact()?;
        assert_eq!(Database::open(path)?.get("x")?.as_deref(), Some("new"));
        assert_eq!(fs::read(&stale)?, partial);
        fs::remove_file(stale)
    })
}
