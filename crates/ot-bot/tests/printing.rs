//! What the command prints may be cut short, as by `otbot story | head`.

use std::process::{Command, Stdio};

#[test]
fn a_reader_that_stops_reading_is_no_reason_to_fall_over() {
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let mut otbot = Command::new(env!("CARGO_BIN_EXE_otbot"));
    let output = otbot.stdout(Stdio::from(writer)).stderr(Stdio::piped()).output().unwrap();
    assert!(output.status.success(), "{}", output.status);
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
}
