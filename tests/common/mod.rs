use std::{fs, io, path::Path};

pub fn with_file(test: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    let dir = std::env::temp_dir().join(format!(
        "rust-kv-database-{}-{}",
        std::process::id(),
        std::thread::current().name().unwrap()
    ));
    fs::create_dir(&dir)?;
    let path = dir.join("data.kv");
    let result = test(&path);
    let cleanup = fs::remove_file(path).and_then(|_| fs::remove_dir(dir));
    result.and(cleanup)
}
