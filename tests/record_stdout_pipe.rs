//! `perfo record inspect ... | head` e a forma de olhar uma amostra rapido.
//! O `println!` do comando entrava em panico com o EPIPE que o `head` deixa,
//! entao um idioma normal de shell imprimia backtrace e saia 101.
//!
//! Dirige o binario de verdade: o defeito estava em como o processo termina,
//! nao em algo que uma chamada de biblioteca mostre.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn wait_until_exit(child: &mut Child, patience: Duration) -> Option<std::process::ExitStatus> {
    let deadline = Instant::now() + patience;
    while Instant::now() < deadline {
        if let Some(status) = child.try_wait().expect("try_wait failed") {
            return Some(status);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

/// Uma gravacao grande o bastante para a resposta passar do buffer do pipe
/// (64 KiB); com uma resposta menor a escrita inteira caberia e o EPIPE nunca
/// chegaria.
fn recording_with_processes(dir: &Path) -> PathBuf {
    let mut samples = Vec::new();
    for second in 0..60 {
        let processes: Vec<serde_json::Value> = (0..30)
            .map(|index| {
                serde_json::json!({
                    "pid": 1000 + index,
                    "name": "proc",
                    "cmd": "/usr/bin/proc --with --a --few --flags",
                    "user": "vitor",
                    "cpu_percent": 1.5,
                    "mem_bytes": 4096,
                    "read_bps": 0,
                    "write_bps": 0,
                    "gpu_percent": 0,
                    "vram_bytes": 0,
                    "tcp_est": 0,
                    "tcp_listen": 0,
                    "udp": 0,
                    "total_sockets": 0,
                    "net_rx_bps": 0,
                    "net_tx_bps": 0,
                    "net_rx_bytes": 0,
                    "net_tx_bytes": 0
                })
            })
            .collect();
        samples.push(serde_json::json!({
            "timestamp": format!("12:00:{second:02}"),
            "processes": processes
        }));
    }

    let payload = serde_json::json!({
        "id": "rec-20260101-000000",
        "filename": "rec-20260101-000000.json",
        "date": "2026-01-01",
        "time": "00:00:00",
        "duration_seconds": 60,
        "duration_label": "1m",
        "metric_focus": "ALL @30p",
        "sample_count": 60,
        "samples": samples
    });

    let path = dir.join("rec-20260101-000000.json");
    std::fs::write(&path, payload.to_string()).expect("write fixture");
    path
}

#[test]
fn an_inspect_whose_consumer_stops_reading_is_not_a_crash() {
    let dir = std::env::temp_dir().join("perfo-inspect-pipe-test");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create test dir");
    let recording = recording_with_processes(&dir);

    let mut child = Command::new(env!("CARGO_BIN_EXE_perfo"))
        .args([
            "record",
            "inspect",
            recording.to_str().expect("utf-8 path"),
            "30",
            "25",
        ])
        .env("PERFO_RECORDINGS_DIR", &dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to start perfo record inspect");

    let mut stdout = child.stdout.take().expect("no stdout");
    let mut first = [0u8; 64];
    stdout
        .read_exact(&mut first)
        .expect("the first chunk of the answer");
    // This is `head -c 64` walking away in the middle of the answer.
    drop(stdout);

    let Some(status) = wait_until_exit(&mut child, Duration::from_secs(10)) else {
        let _ = child.kill();
        panic!("kept writing to a pipe nobody reads");
    };
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("no stderr")
        .read_to_string(&mut stderr)
        .expect("failed to read stderr");

    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        !stderr.contains("panicked"),
        "a closed consumer produced a panic: {stderr}"
    );
    assert_ne!(
        status.code(),
        Some(101),
        "101 is the panic exit code: {status:?}"
    );
}
