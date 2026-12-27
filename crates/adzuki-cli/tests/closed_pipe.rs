//! `adzuki … | head`: a reader that has enough ends the program without a panic.
#![cfg(unix)]

use std::io::Read;
use std::process::{Command, Stdio};

#[test]
fn a_reader_that_leaves_is_no_panic() {
    let f = std::env::temp_dir().join(format!("adzuki-pipe-{}.beancount", std::process::id()));
    let open: String = (0..20_000)
        .map(|i| format!("2024-01-01 open Assets:Bank:A{i}\n"))
        .collect();
    std::fs::write(&f, open).unwrap();
    let mut run = Command::new(env!("CARGO_BIN_EXE_adzuki"))
        .arg("query")
        .arg(&f)
        .arg("SELECT account FROM #accounts")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut first = [0; 8];
    run.stdout.take().unwrap().read_exact(&mut first).unwrap();
    let out = run.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(out.status.code(), Some(141));
    std::fs::remove_file(&f).unwrap();
}
