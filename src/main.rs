use rust_kv_database::{Database, MAX_VALUE};
use std::io::{self, BufRead, IsTerminal, Read, Write};

const MAX_LINE: usize = "SET  ".len() + u16::MAX as usize + MAX_VALUE;

fn main() -> io::Result<()> {
    let mut db = Database::open("data.kv")?;
    let stdin = io::stdin();
    let interactive = stdin.is_terminal();
    let mut input = stdin.lock();
    let mut out = io::stdout().lock();
    let mut bytes = Vec::new();
    loop {
        if interactive {
            write!(out, "kv> ")?;
            out.flush()?;
        }
        bytes.clear();
        // Два дополнительных байта нужны для CRLF
        let mut line = input.by_ref().take((MAX_LINE + 2) as u64);
        if line.read_until(b'\n', &mut bytes)? == 0 {
            break;
        }
        if bytes.last() == Some(&b'\n') {
            bytes.pop();
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
        } else if bytes.len() > MAX_LINE {
            input.skip_until(b'\n')?;
        }
        if bytes.len() > MAX_LINE {
            writeln!(out, "ERR size")?;
            continue;
        }
        match std::str::from_utf8(&bytes) {
            Ok("EXIT") => break,
            Ok("") => continue,
            Ok(command) => execute(&mut db, command, &mut out)?,
            Err(_) => writeln!(out, "ERR utf8")?,
        }
    }
    out.flush()
}

fn execute(db: &mut Database, line: &str, out: &mut impl Write) -> io::Result<()> {
    if line.contains('\r') {
        return writeln!(out, "ERR syntax");
    }
    if let Some((command @ ("EXPORT" | "IMPORT"), path)) = line.split_once(' ') {
        if path.trim().is_empty() {
            return writeln!(out, "ERR syntax");
        }
        if command == "EXPORT" {
            db.export(path)?;
        } else {
            db.import_checked(path, |key, value| {
                if key.contains([' ', '\r', '\n']) || value.contains(['\r', '\n']) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "пара из снимка несовместима с консолью",
                    ));
                }
                Ok(())
            })?;
        }
        return writeln!(out, "OK");
    }
    // Всё после второго пробела относится к значению
    let mut parts = line.splitn(3, ' ');
    let command = parts.next().unwrap_or_default();
    let key = parts.next();
    let value = parts.next();
    if key.is_some_and(|k| k.len() > u16::MAX as usize)
        || value.is_some_and(|v| v.len() > MAX_VALUE)
    {
        return writeln!(out, "ERR size");
    }
    match (command, key, value) {
        (_, Some(""), _) => writeln!(out, "ERR syntax"),
        ("SET", Some(key), Some(value)) => {
            db.set(key, value)?;
            writeln!(out, "OK")
        }
        ("GET", Some(key), None) => match db.get(key)? {
            Some(value) => writeln!(out, "VALUE {value}"),
            None => writeln!(out, "MISSING"),
        },
        ("DELETE", Some(key), None) => {
            writeln!(out, "{}", if db.delete(key)? { "OK" } else { "MISSING" })
        }
        ("KEYS", None, None) => writeln!(out, "KEYS {}", db.keys().join(" ")),
        ("STATS", None, None) => {
            let stats = db.stats()?;
            writeln!(
                out,
                "STATS keys={} records={} bytes={}",
                stats.keys, stats.records, stats.bytes
            )
        }
        ("COMPACT", None, None) => {
            db.compact()?;
            writeln!(out, "OK")
        }
        _ => writeln!(out, "ERR syntax"),
    }
}
