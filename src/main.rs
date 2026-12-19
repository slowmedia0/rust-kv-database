use rust_kv_database::Database;
use std::io::{self, BufRead, IsTerminal, Write};

fn main() -> io::Result<()> {
    let mut db = Database::open("data.kv")?;
    let stdin = io::stdin();
    let interactive = stdin.is_terminal();
    let mut lines = stdin.lock().lines();
    loop {
        if interactive {
            print!("kv> ");
            io::stdout().flush()?;
        }
        let Some(line) = lines.next() else { break };
        let line = line?;
        if line == "EXIT" {
            break;
        }
        if !line.is_empty() {
            execute(&mut db, &line)?;
        }
    }
    Ok(())
}

fn execute(db: &mut Database, line: &str) -> io::Result<()> {
    // Всё после второго пробела относится к значению
    let mut parts = line.splitn(3, ' ');
    let command = parts.next().unwrap_or_default();
    match (command, parts.next(), parts.next()) {
        ("SET", Some(key), Some(value)) if !key.is_empty() => {
            db.set(key, value)?;
            println!("OK");
        }
        ("GET", Some(key), None) if !key.is_empty() => match db.get(key)? {
            Some(value) => println!("VALUE {value}"),
            None => println!("MISSING"),
        },
        ("DELETE", Some(key), None) if !key.is_empty() => {
            println!("{}", if db.delete(key)? { "OK" } else { "MISSING" });
        }
        ("KEYS", None, None) => println!("KEYS {}", db.keys().join(" ")),
        ("COMPACT", None, None) => {
            db.compact()?;
            println!("OK");
        }
        _ => println!("ERR syntax"),
    }
    Ok(())
}