//! Session recordings: the flight recorder's on-disk format and CLI.

mod export;
mod format;
mod offsets;
mod paths;
pub mod spool;
mod store;
#[cfg(test)]
mod test_support;
mod timeline;

pub use export::export_from_stdin;
pub use format::format_duration;
pub use offsets::{inspect_recording, load_offsets, recording_window, scan_sample_offsets};
pub use paths::{
    default_recordings_dir, get_config, get_home_dir, recording_path_for_target,
    resolve_recording_path, DEFAULT_MAX_RECORDINGS,
};
pub use store::{
    delete_recording, delete_recording_by_id, get_recording, get_recordings_list, list_recordings,
    prune_recordings, save_recording, save_session_data,
};
pub use timeline::{get_timeline, timeline_series};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;

#[derive(Serialize, Deserialize, Debug)]
pub struct RecordingMetadata {
    pub id: String,
    pub filename: String,
    pub path: String,
    pub date: String,
    pub time: String,
    pub duration: String,
    pub duration_seconds: u64,
    pub sample_count: usize,
    pub metric_focus: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct RecordingPayload {
    pub id: String,
    pub filename: String,
    pub date: String,
    pub time: String,
    pub duration_seconds: u64,
    pub duration_label: String,
    pub metric_focus: String,
    pub sample_count: usize,
    pub samples: Value,
}

/// Escreve uma linha em stdout sem panicar quando o consumidor fecha o pipe.
///
/// `perfo record inspect ... | head` fechava a saida no meio da resposta e o
/// `println!` entrava em panico com EPIPE: exit 101 e backtrace na saida de um
/// comando que so deveria terminar. O `stream` ja fazia a escrita explicita por
/// esse motivo; as respostas de `record` passaram a usar o mesmo caminho.
// qual:allow(test_quality, untested) reason: "o EPIPE dela e exercitado por tests/record_stdout_pipe.rs, que dirige o binario real; o call-graph nao atravessa essa fronteira"
pub(super) fn write_stdout_line(text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    out.write_all(text.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()
}

// qual:allow(test_quality, untested) reason: "subcommand router; every branch it calls is tested on its own"
pub fn dispatch(subcmd: &str, args: &[String]) -> io::Result<()> {
    match subcmd {
        "list" => list_recordings(),
        "save" => save_recording(args.first().map(|s| s.as_str())),
        // Gravacao despejada em disco enquanto acontece, para a gravacao nao
        // morar na RAM do shell. Ver src/recordings/spool.rs.
        "append" => spool::append_samples(args.first().map(|s| s.as_str())),
        "finish" => {
            let dur = args
                .get(1)
                .and_then(|s| s.parse::<u64>().ok())
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "Missing duration in seconds for `record finish`",
                    )
                })?;
            let focus = args.get(2).map(|s| s.as_str()).unwrap_or("ALL");
            let meta = spool::finish_recording(args.first().map(|s| s.as_str()), dur, focus)?;
            let json_str = serde_json::to_string(&meta).map_err(io::Error::other)?;
            write_stdout_line(&json_str)
        }
        "discard" => spool::discard_spool(args.first().map(|s| s.as_str())),
        "window" => {
            let idx = args
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let win = args
                .get(2)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(15);
            spool::window_from_spool(args.first().map(|s| s.as_str()), idx, win)
        }
        "get" => get_recording(args.first().map(|s| s.as_str())),
        "delete" => delete_recording(args.first().map(|s| s.as_str())),
        "timeline" => {
            let target = args.first().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Missing recording path or ID")
            })?;
            get_timeline(target)
        }
        "inspect" => {
            let target = args.first().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "Missing recording path or ID")
            })?;
            let idx = args
                .get(1)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            let win = args
                .get(2)
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(15);
            inspect_recording(target, idx, win)
        }
        other => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("Unknown record subcommand: {}", other),
        )),
    }
}
