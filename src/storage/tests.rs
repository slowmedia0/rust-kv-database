use super::*;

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
