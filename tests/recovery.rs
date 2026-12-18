mod common;
use common::with_file;
use rust_kv_database::Database;
use std::{fs, io};

#[test]
fn truncated_record_is_discarded() -> io::Result<()> {
    with_file(|path| {
        Database::open(path)?.set("x", "abc")?;
        let file = fs::OpenOptions::new().write(true).open(path)?;
        file.set_len(file.metadata()?.len() - 1)?;
        assert!(Database::open(path)?.keys().is_empty());
        Ok(())
    })
}

#[test]
fn recover_each_cut_and_append() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "old")?;
        let start = fs::metadata(path)?.len() as usize;
        db.set("x", "новое")?;
        drop(db);
        let bytes = fs::read(path)?;
        for cut in start + 1..bytes.len() {
            fs::write(path, &bytes[..cut])?;
            let mut db = Database::open(path)?;
            assert_eq!(db.get("x")?.as_deref(), Some("old"));
            drop(db);
            assert_eq!(fs::read(path)?, bytes[..start]);
            let mut db = Database::open(path)?;
            db.set("y", "ok")?;
            drop(db);
            assert_eq!(Database::open(path)?.get("y")?.as_deref(), Some("ok"));
        }
        Ok(())
    })
}

#[test]
fn corrupt_bytes_are_never_repaired() -> io::Result<()> {
    with_file(|path| {
        Database::open(path)?.set("key", "value")?;
        let original = fs::read(path)?;
        for i in 0..original.len() {
            let mut damaged = original.clone();
            damaged[i] ^= 1;
            fs::write(path, &damaged)?;
            let error = Database::open(path).err().unwrap();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData, "byte {i}");
            assert_eq!(fs::read(path)?, damaged);
        }
        for tail in [
            &b"?"[..],
            b"REC2\0\0",
            b"REC2\x01\0\x01\0\x10",
            b"REC2\x01\0\0\0\0\x10",
            b"REC2\x01\0\x01\0\0\0\x00",
        ] {
            let damaged = [original.as_slice(), tail].concat();
            fs::write(path, &damaged)?;
            assert!(Database::open(path).is_err());
            assert_eq!(fs::read(path)?, damaged);
        }
        Ok(())
    })
}

#[test]
fn interrupted_delete_keeps_previous_value() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "old")?;
        drop(db);
        let before = fs::read(path)?;
        let mut db = Database::open(path)?;
        db.delete("x")?;
        drop(db);

        let deleted = fs::read(path)?;
        for cut in before.len() + 1..deleted.len() {
            fs::write(path, &deleted[..cut])?;
            let mut reopened = Database::open(path)?;
            assert_eq!(reopened.get("x")?.as_deref(), Some("old"));
            drop(reopened);
            assert_eq!(fs::read(path)?, before);
        }
        Ok(())
    })
}

#[test]
fn partial_bad_checksum_preserves_evidence() -> io::Result<()> {
    with_file(|path| {
        Database::open(path)?.set("x", "old")?;
        let mut bytes = fs::read(path)?;
        bytes.pop();
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(path, &bytes)?;
        assert!(matches!(Database::open(path),Err(e) if e.kind()==io::ErrorKind::InvalidData));
        assert_eq!(fs::read(path)?, bytes);
        Ok(())
    })
}

#[test]
fn invalid_utf8_before_truncation_is_not_discarded() -> io::Result<()> {
    with_file(|path| {
        Database::open(path)?.set("x", "hello")?;
        let mut bytes = fs::read(path)?;
        bytes.truncate(bytes.len() - 6);
        *bytes.last_mut().unwrap() = 0xff;
        fs::write(path, &bytes)?;
        assert!(Database::open(path).is_err());
        assert_eq!(fs::read(path)?, bytes);
        Ok(())
    })
}

#[test]
fn record_matches_rkv2_layout() -> io::Result<()> {
    with_file(|path| {
        // Эталонные суммы независимо вычислены через zlib.crc32
        let expected = b"\0\0RKV2\r\nREC2\x01\0\x03\0\0\0\x75\x75\x69\x8bxold\xed\x5a\xb5\x0b";
        Database::open(path)?.set("x", "old")?;
        assert_eq!(fs::read(path)?, expected);
        Ok(())
    })
}

#[test]
fn nonempty_file_with_short_signature_is_preserved() -> io::Result<()> {
    with_file(|path| {
        let signature = b"\0\0RKV2\r\n";
        for end in 1..signature.len() {
            fs::write(path, &signature[..end])?;
            assert!(Database::open(path).is_err());
            assert_eq!(fs::read(path)?, signature[..end]);
        }
        Ok(())
    })
}

#[test]
fn truncated_character_must_fit_declared_length() -> io::Result<()> {
    with_file(|path| {
        Database::open(path)?.set("x", "ab")?;
        let mut bytes = fs::read(path)?;
        bytes.truncate(bytes.len() - 5);
        // До конца значения остался один байт, а символу нужно ещё три
        *bytes.last_mut().unwrap() = 0xf0;
        fs::write(path, &bytes)?;
        assert!(Database::open(path).is_err());
        assert_eq!(fs::read(path)?, bytes);
        Ok(())
    })
}

#[test]
fn partial_length_at_value_limit_can_be_recovered() -> io::Result<()> {
    with_file(|path| {
        Database::open(path)?.set("x", "old")?;
        let original = fs::read(path)?;
        let mut bytes = original.clone();
        bytes.extend_from_slice(b"REC2\x01\0\0\0\x10");
        fs::write(path, bytes)?;
        assert_eq!(Database::open(path)?.get("x")?.as_deref(), Some("old"));
        assert_eq!(fs::read(path)?, original);
        Ok(())
    })
}

#[test]
fn replay_keeps_offsets_across_buffer_boundaries() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        let value = "a".repeat(8192 - 19 - 2);
        db.set("a", &value)?;
        db.set("b", "second")?;
        let end = fs::metadata(path)?.len();
        db.set("b", &"я".repeat(9000))?;
        drop(db);

        fs::OpenOptions::new()
            .write(true)
            .open(path)?
            .set_len(end + 8193)?;
        let mut db = Database::open(path)?;
        assert_eq!(fs::metadata(path)?.len(), end);
        assert_eq!(db.get("a")?.as_deref(), Some(value.as_str()));
        assert_eq!(db.get("b")?.as_deref(), Some("second"));
        db.set("c", "third")?;
        drop(db);
        assert_eq!(Database::open(path)?.get("c")?.as_deref(), Some("third"));
        Ok(())
    })
}

#[test]
fn checksum_error_reports_start_of_second_record() -> io::Result<()> {
    with_file(|path| {
        let mut db = Database::open(path)?;
        db.set("x", "old")?;
        db.set("x", "new")?;
        drop(db);
        let mut bytes = fs::read(path)?;
        *bytes.last_mut().unwrap() ^= 1;
        fs::write(path, &bytes)?;
        let error = Database::open(path).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("CRC32 записи"));
        assert!(error.to_string().contains("смещению 30"));
        assert_eq!(fs::read(path)?, bytes);
        Ok(())
    })
}
