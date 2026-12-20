use rust_kv_database::{Database, MAX_VALUE};
use std::io::{self, BufRead, IsTerminal, Read, Write};

const SEPARATORS: [char; 2] = [' ', '\t'];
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
            Ok(line) => match line.trim_matches(SEPARATORS) {
                "EXIT" => break,
                "" => continue,
                _ => execute(&mut db, line, &mut out)?,
            },
            Err(_) => writeln!(out, "ERR utf8")?,
        }
    }
    out.flush()
}

fn execute(db: &mut Database, line: &str, out: &mut impl Write) -> io::Result<()> {
    if line.contains('\r') {
        return writeln!(out, "ERR syntax");
    }
    let line = line.trim_start_matches(SEPARATORS);
    let (command, args) = line.split_once(SEPARATORS).unwrap_or((line, ""));
    let args = args.trim_start_matches(SEPARATORS);
    if matches!(command, "EXPORT" | "IMPORT") {
        let path = args.trim_end_matches(SEPARATORS);
        if path.trim().is_empty() {
            return writeln!(out, "ERR syntax");
        }
        if command == "EXPORT" {
            db.export(path)?;
        } else {
            db.import_checked(path, |key, value| {
                if key.contains([' ', '\t', '\r', '\n']) || value.contains(['\r', '\n']) {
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
    // После ключа SET пропускаем ровно один разделитель, остальное входит в значение
    let args = if command == "SET" {
        args
    } else {
        args.trim_end_matches(SEPARATORS)
    };
    let mut parts = args.splitn(2, SEPARATORS);
    let key = parts.next().filter(|k| !k.is_empty());
    let value = parts.next();
    if key.is_some_and(|k| k.len() > u16::MAX as usize)
        || value.is_some_and(|v| v.len() > MAX_VALUE)
    {
        return writeln!(out, "ERR size");
    }
    match (command, key, value) {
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
