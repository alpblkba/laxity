//! the session log a live session writes beside its recording, run through the binary on UDP sessions over loopback.
#![cfg(feature = "tui")]

use std::net::UdpSocket;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn laxity(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_laxity"));
    command.args(args);
    command
}

/// the log appears after the viewer has bound its port, so a datagram sent once it exists is not lost to a socket that is not there yet.
fn wait_for(log: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !log.is_file() {
        assert!(
            Instant::now() < deadline,
            "no session log at {}",
            log.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn lines(log: &Path) -> Vec<String> {
    std::fs::read_to_string(log)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn a_udp_session_logs_its_source_what_the_pane_received_its_failures_and_its_end() {
    let dir = std::env::temp_dir().join(format!("laxity-session-log-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let demo = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../laxity-tui/demo/same-region-contention.bin"
    ))
    .unwrap();
    let text = b"hello from the session log test\n";
    let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
    let free_port = || {
        UdpSocket::bind("0.0.0.0:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    };

    // a session that records: the first line, a line the pane received, and the end with its counts.
    let port = free_port();
    let record = dir.join("telemetry.bin");
    let log = dir.join("telemetry.log");
    let session = laxity(&[
        "tui",
        "--udp",
        &port.to_string(),
        "--headless",
        "--duration",
        "2",
    ])
    .args(["--record", record.to_str().unwrap()])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    wait_for(&log);
    sender.send_to(text, ("127.0.0.1", port)).unwrap();
    for chunk in demo.chunks(256) {
        sender.send_to(chunk, ("127.0.0.1", port)).unwrap();
    }
    let out = session.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let recorded = std::fs::read(&record).unwrap();
    assert_eq!(recorded, [&text[..], &demo].concat());
    let replay = laxity(&["tui", "--file", record.to_str().unwrap(), "--headless"])
        .output()
        .unwrap();
    let frames = String::from_utf8_lossy(&replay.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("accepted_frames=").map(str::to_string))
        .unwrap();

    let logged = lines(&log);
    assert!(
        logged[0].starts_with(&format!(
            "source udp 0.0.0.0:{port}, recording {}, started at unix time ",
            record.display()
        )) && logged[0].ends_with(" UTC"),
        "{}",
        logged[0]
    );
    let mut last = 0.0;
    let said: Vec<&str> = logged[1..]
        .iter()
        .map(|line| {
            let (seconds, said) = line.split_once(' ').unwrap();
            assert_eq!(seconds.split_once('.').unwrap().1.len(), 3, "{line}");
            let seconds: f64 = seconds.parse().unwrap();
            assert!(seconds >= last, "{line}");
            last = seconds;
            said
        })
        .collect();
    assert!(
        said.contains(&"hello from the session log test"),
        "{said:?}"
    );
    assert_eq!(
        said.last().unwrap().to_string(),
        format!(
            "session ended after {} bytes and {frames} frames",
            recorded.len()
        )
    );

    // a port another socket holds: the session cannot open its source, and the log says so.
    let held = UdpSocket::bind("0.0.0.0:0").unwrap();
    let port = held.local_addr().unwrap().port();
    let record = dir.join("held.bin");
    let out = laxity(&[
        "tui",
        "--udp",
        &port.to_string(),
        "--headless",
        "--duration",
        "1",
    ])
    .args(["--record", record.to_str().unwrap()])
    .output()
    .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let logged = lines(&dir.join("held.log"));
    assert!(
        logged[1..]
            .iter()
            .any(|line| line.contains(" source open failed: ")),
        "{logged:?}"
    );

    // a directory where the recording would go: the recording cannot open, and the log says so.
    let port = free_port();
    let record = dir.join("taken.bin");
    std::fs::create_dir_all(&record).unwrap();
    let log = dir.join("taken.log");
    let session = laxity(&[
        "tui",
        "--udp",
        &port.to_string(),
        "--headless",
        "--duration",
        "1",
    ])
    .args(["--record", record.to_str().unwrap()])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .unwrap();
    wait_for(&log);
    sender.send_to(text, ("127.0.0.1", port)).unwrap();
    let out = session.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(1));
    let logged = lines(&log);
    assert!(
        logged[1..]
            .iter()
            .any(|line| line.contains(" recorder open failed: ")),
        "{logged:?}"
    );

    std::fs::remove_dir_all(&dir).unwrap();
}
