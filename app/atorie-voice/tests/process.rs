use std::{
    io::{BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
const BIN: &str = env!("CARGO_BIN_EXE_atorie-voice");
#[test]
fn stdin_close_exits_within_500ms_even_for_unavailable_sources() {
    for args in [
        vec!["--mic", "default"],
        vec!["--wav", "private-nonexistent-file.wav", "--fast"],
        vec!["--mic", "private-id", "--model", "private-model.onnx"],
    ] {
        let mut child = Command::new(BIN)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        let reader = thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            let mut text = String::new();
            stdout.read_line(&mut text).unwrap();
            tx.send(()).unwrap();
            stdout.read_to_string(&mut text).unwrap();
            text
        });
        // Wait until the child is running: macOS cold dyld/code-signing startup is
        // outside the child's control and can itself exceed the shutdown deadline. The
        // 500 ms shutdown deadline below is not relaxed.
        if rx.recv_timeout(Duration::from_secs(20)).is_err() {
            child.kill().unwrap();
            panic!("child startup timeout");
        }
        let mut input = child.stdin.take().unwrap();
        // Also exercise oversize/malformed lines without leaking their contents.
        input.write_all(&vec![b'x'; 5000]).unwrap();
        input.write_all(b"\n").unwrap();
        let start = Instant::now();
        drop(input);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if start.elapsed() >= Duration::from_millis(500) {
                child.kill().unwrap();
                panic!("stdin EOF exceeded 500 ms")
            }
            thread::sleep(Duration::from_millis(2));
        }
        let output = child.wait_with_output().unwrap();
        assert!(output.stderr.is_empty());
        let text = reader.join().unwrap();
        assert!(!text.contains("private-"));
        for line in text.lines() {
            assert!(atorie_voice::wire::Message::parse(line).is_ok());
        }
    }
}
#[test]
fn list_exits_without_stdin_and_has_one_mics_line() {
    let output = Command::new(BIN)
        .arg("--list")
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(matches!(
        atorie_voice::wire::Message::parse(text.trim()),
        Ok(atorie_voice::wire::Message::Mics { .. })
    ));
}
