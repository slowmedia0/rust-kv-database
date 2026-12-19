use rust_kv_database::Database;
use std::path::Path;
use std::time::Instant;
use std::{fs, io};

fn main() -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!("rust-kv-database-bench-{}", std::process::id()));
    fs::create_dir(&dir)?;
    let path = dir.join("data.kv");
    for count in [100, 1_000, 10_000] {
        measure(&path, count)?;
        fs::remove_file(&path)?;
    }
    fs::remove_dir(dir)
}

fn micros(start: Instant, count: usize) -> f64 {
    start.elapsed().as_secs_f64() * 1_000_000.0 / count as f64
}

fn measure(path: &Path, count: usize) -> io::Result<()> {
    let keys: Vec<_> = (0..count).map(|i| format!("k{i}")).collect();
    let value = "v".repeat(64);
    let mut db = Database::open(path)?;
    let start = Instant::now();
    for key in &keys {
        db.set(key, &value)?;
    }
    let set = micros(start, count);

    let start = Instant::now();
    for key in &keys {
        assert_eq!(db.get(key)?.as_deref(), Some(value.as_str()));
    }
    let get = micros(start, count);

    let half = count / 2;
    let start = Instant::now();
    for key in &keys[..half] {
        assert!(db.delete(key)?);
    }
    let delete = micros(start, half);
    drop(db);

    let start = Instant::now();
    let mut db = Database::open(path)?;
    let open = start.elapsed().as_secs_f64() * 1000.0;
    let before = fs::metadata(path)?.len();
    let start = Instant::now();
    db.compact()?;
    let compact = start.elapsed().as_secs_f64() * 1000.0;
    drop(db);

    let after = fs::metadata(path)?.len();
    let mut db = Database::open(path)?;
    assert_eq!(db.keys().len(), count - half);
    for key in &keys[half..] {
        assert_eq!(db.get(key)?.as_deref(), Some(value.as_str()));
    }
    println!("{count} ключей: SET {set:.2}, GET {get:.2}, DELETE {delete:.2} мкс/запрос");
    println!("OPEN {open:.2} мс, COMPACT {compact:.2} мс, {before} -> {after} байт");
    Ok(())
}
