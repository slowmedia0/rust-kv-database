use super::*;

#[cfg(unix)]
#[test]
fn failed_directory_sync_blocks_writes_until_reopen() -> io::Result<()> {
    let path = std::env::temp_dir().join(format!("rust-kv-database-sync-{}", std::process::id()));
    let mut journal = Journal::create(&path)?;
    let offset = journal.append("x", Some("old"))?;
    // Обычный файл не может быть родительским каталогом
    assert!(journal.sync_directory(&path.join("missing/data")).is_err());
    assert!(journal.append("x", Some("new")).is_err());
    assert!(journal.sync().is_err());
    assert_eq!(journal.read_at(offset)?.value.as_deref(), Some("old"));
    drop(journal);

    let mut db = crate::Database::open(&path)?;
    assert_eq!(db.get("x")?.as_deref(), Some("old"));
    db.set("x", "new")?;
    drop(db);
    std::fs::remove_file(path)
}

#[test]
fn reopen_and_read_by_offset() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("rust-kv-database-log-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let path = dir.join("data");
    let mut log = Journal::open(&path)?;
    let first = log.append("имя", Some("Ира"))?;
    let empty = log.append("имя", Some(""))?;
    assert_eq!(log.read_at(first)?.key, "имя");
    let deleted = log.append("имя", None)?;
    drop(log);
    let mut log = Journal::open(&path)?;
    assert_eq!(log.read_at(deleted)?.value, None);
    assert_eq!(log.read_at(first)?.value.as_deref(), Some("Ира"));
    assert_eq!(log.file.stream_position()?, empty);
    assert_eq!(log.read_at(empty)?.value.as_deref(), Some(""));
    drop(log);
    std::fs::remove_file(path)?;
    std::fs::remove_dir(dir)
}
