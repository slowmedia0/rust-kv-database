mod common;

use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

fn session(dir: &Path, commands: &str) -> io::Result<String> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rust-kv-database"))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(commands.as_bytes())?;
    let output = child.wait_with_output()?;
    assert!(output.status.success());
    Ok(String::from_utf8(output.stdout).unwrap())
}

#[test]
fn commands_survive_restart() -> io::Result<()> {
    common::with_file(|path| {
        let dir = path.parent().unwrap();
        let reply = session(
            dir,
            "SET city Нижний Новгород\nGET\nCOMPACT\nEXIT\nDELETE city\n",
        )?;
        assert_eq!(reply, "OK\nERR syntax\nOK\n");
        let reply = session(dir, "KEYS\nGET city\nDELETE city\nGET city\n")?;
        assert_eq!(reply, "KEYS city\nVALUE Нижний Новгород\nOK\nMISSING\n");
        Ok(())
    })
}

#[test]
fn oversized_input_does_not_change_the_next_command() -> io::Result<()> {
    common::with_file(|path| {
        let key = "k".repeat(u16::MAX as usize);
        let value = "x".repeat(rust_kv_database::MAX_VALUE);
        let commands = format!(
            "SET {key} {value}\r\nSET x old\nSET x {value}x\nSET {key}k v\nSET {key} {value}яDELETE x\nGET x"
        );
        let dir = path.parent().unwrap();
        assert_eq!(
            session(dir, &commands)?,
            "OK\nOK\nERR size\nERR size\nERR size\nVALUE old\n"
        );
        Ok(())
    })
}

#[cfg(target_os = "linux")]
#[test]
fn failed_output_preserves_the_write_without_panicking() -> io::Result<()> {
    common::with_file(|path| {
        let dir = path.parent().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_rust-kv-database"))
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(std::fs::OpenOptions::new().write(true).open("/dev/full")?)
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().unwrap().write_all(b"SET x saved\n")?;
        let output = child.wait_with_output()?;
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(session(dir, "GET x\n")?, "VALUE saved\n");
        Ok(())
    })
}

#[test]
fn stats_survive_restart() -> io::Result<()> {
    common::with_file(|path| {
        let dir = path.parent().unwrap();
        let reply = session(dir, "STATS\nSET x old\nSET x new\nDELETE z\nSTATS\n")?;
        assert_eq!(
            reply,
            "STATS keys=0 records=0 bytes=8\nOK\nOK\nMISSING\nSTATS keys=1 records=2 bytes=52\n"
        );
        let reply = session(dir, "STATS\nDELETE x\nSTATS\nCOMPACT\nSTATS\n")?;
        assert_eq!(reply, "STATS keys=1 records=2 bytes=52\nOK\nSTATS keys=0 records=3 bytes=71\nOK\nSTATS keys=0 records=0 bytes=8\n");
        assert_eq!(session(dir, "STATS x\n")?, "ERR syntax\n");
        Ok(())
    })
}

#[test]
fn snapshot_path_with_spaces() -> io::Result<()> {
    common::with_file(|path| {
        let dir = path.parent().unwrap();
        let reply = session(
            dir,
            "IMPORT\nEXPORT \nSET x old\n  EXPORT\t  my copy.rks  \nDELETE x\nIMPORT    my copy.rks\t\nGET x\n",
        )?;
        assert_eq!(reply, "ERR syntax\nERR syntax\nOK\nOK\nOK\nOK\nVALUE old\n");
        std::fs::remove_file(dir.join("my copy.rks"))
    })
}

#[test]
fn import_rejects_pairs_outside_cli_syntax() -> io::Result<()> {
    common::with_file(|path| {
        let dir = path.parent().unwrap();
        assert_eq!(
            session(dir, "SET a local\r\nSET b one\rtwo\nGET b\n")?,
            "OK\nERR syntax\nMISSING\n"
        );
        let original = std::fs::read(path)?;
        for (key, value) in [
            ("b c", "ok"),
            ("b\tc", "ok"),
            ("b\nc", "ok"),
            ("b", "one\ntwo"),
        ] {
            let source = dir.join("source.kv");
            let mut db = rust_kv_database::Database::open(&source)?;
            db.set("a", "new")?;
            db.set(key, value)?;
            db.export(dir.join("copy.rks"))?;
            drop(db);
            let mut child = Command::new(env!("CARGO_BIN_EXE_rust-kv-database"))
                .current_dir(dir)
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(b"IMPORT copy.rks\n")?;
            let result = child.wait_with_output()?;
            assert!(!result.status.success());
            assert!(String::from_utf8_lossy(&result.stderr).contains("несовместима"));
            assert_eq!(std::fs::read(path)?, original);
            std::fs::remove_file(source)?;
            std::fs::remove_file(dir.join("copy.rks"))?;
        }
        Ok(())
    })
}

#[test]
fn command_whitespace_preserves_values() -> io::Result<()> {
    common::with_file(|path| {
        let dir = path.parent().unwrap();
        let reply = session(
            dir,
            " \t\n  SET\t  city  Нижний  Новгород\t \r\n    GET   city \t\n\tKEYS  \n",
        )?;
        assert_eq!(reply, "OK\nVALUE  Нижний  Новгород\t \nKEYS city\n");
        let reply = session(
            dir,
            concat!(
                "SET x \nGET\tx\nGET city extra\nDELETE city extra\n",
                "DELETE\t city  \n COMPACT \n STATS\t\n EXIT  \nGET x\n"
            ),
        )?;
        assert_eq!(
            reply,
            "OK\nVALUE \nERR syntax\nERR syntax\nOK\nOK\nSTATS keys=1 records=1 bytes=27\n"
        );
        Ok(())
    })
}
