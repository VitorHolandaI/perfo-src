//! The byte-offset index that makes scrubbing a long recording O(1), and the
//! `record inspect` window built on it.
//!
//! The scalar reduction a chart draws lives in `timeline.rs`.

use serde_json::Value;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::paths::{get_config, resolve_recording_path};
use super::timeline::{process_list, sidecar_is_current};

const SAMPLES_MARKER: &[u8] = b"\"samples\"";

#[derive(PartialEq)]
enum ScanPhase {
    /// Procurando `"samples"` no cabecalho.
    Marker,
    /// Depois do marcador, esperando o `[` (o espaco e o dois-pontos sao opcionais).
    Bracket,
    /// Dentro do array, contando chaves e respeitando string/escape.
    Samples,
    /// Achou o fim do array ou um byte que nao podia estar ali.
    Done,
}

/// Maquina de estados do scanner, alimentada byte a byte.
///
/// Separada da leitura para o mesmo codigo servir a varredura em memoria e a
/// varredura em streaming: `record timeline` de uma gravacao de 2 h nao pode
/// carregar 108 MB so para descobrir onde cada amostra comeca.
struct OffsetScanner {
    offsets: Vec<(u64, u64)>,
    phase: ScanPhase,
    position: u64,
    marker_window: Vec<u8>,
    in_str: bool,
    escaped: bool,
    depth: usize,
    sample_start: u64,
}

impl OffsetScanner {
    fn new() -> Self {
        Self {
            offsets: Vec::new(),
            phase: ScanPhase::Marker,
            position: 0,
            marker_window: Vec::with_capacity(SAMPLES_MARKER.len()),
            in_str: false,
            escaped: false,
            depth: 0,
            sample_start: 0,
        }
    }

    fn feed(&mut self, byte: u8) {
        let position = self.position;
        self.position += 1;
        match self.phase {
            ScanPhase::Marker => self.feed_marker(byte),
            ScanPhase::Bracket => self.feed_bracket(byte),
            ScanPhase::Samples => self.feed_sample_byte(byte, position),
            ScanPhase::Done => {}
        }
    }

    fn feed_marker(&mut self, byte: u8) {
        self.marker_window.push(byte);
        if self.marker_window.len() > SAMPLES_MARKER.len() {
            self.marker_window.remove(0);
        }
        if self.marker_window == SAMPLES_MARKER {
            self.phase = ScanPhase::Bracket;
        }
    }

    fn feed_bracket(&mut self, byte: u8) {
        if byte == b'[' {
            self.phase = ScanPhase::Samples;
        } else if !byte.is_ascii_whitespace() && byte != b':' {
            self.phase = ScanPhase::Done;
        }
    }

    fn feed_sample_byte(&mut self, byte: u8, position: u64) {
        if self.escaped {
            self.escaped = false;
            return;
        }
        if byte == b'\\' && self.in_str {
            self.escaped = true;
            return;
        }
        if byte == b'"' {
            self.in_str = !self.in_str;
            return;
        }
        if self.in_str {
            return;
        }
        match byte {
            b'{' => {
                if self.depth == 0 {
                    self.sample_start = position;
                }
                self.depth += 1;
            }
            b'}' => {
                self.depth = self.depth.saturating_sub(1);
                if self.depth == 0 {
                    self.offsets.push((self.sample_start, position + 1));
                }
            }
            b']' if self.depth == 0 => self.phase = ScanPhase::Done,
            _ => {}
        }
    }
}

pub fn scan_sample_offsets(bytes: &[u8]) -> Vec<(u64, u64)> {
    let mut scanner = OffsetScanner::new();
    for &byte in bytes {
        scanner.feed(byte);
    }
    scanner.offsets
}

/// Mesma varredura, lendo o arquivo em blocos. O pico de memoria passa a ser o
/// bloco, nao a gravacao inteira.
fn scan_sample_offsets_reader(mut reader: impl io::Read) -> io::Result<Vec<(u64, u64)>> {
    let mut scanner = OffsetScanner::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut chunk)?;
        if read == 0 {
            return Ok(scanner.offsets);
        }
        for &byte in &chunk[..read] {
            scanner.feed(byte);
        }
    }
}

/// The `.offsets.bin` sidecar that indexes a recording's samples.
fn offsets_sidecar_path(path: &Path) -> PathBuf {
    let mut sidecar = path.to_path_buf();
    let stem = sidecar
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("rec");
    sidecar.set_file_name(format!("{}.offsets.bin", stem));
    sidecar
}

/// Each entry is a little-endian `(start, end)` pair of u64 byte offsets, so
/// one sample costs 16 bytes and a trailing partial pair is ignored.
const OFFSET_ENTRY_BYTES: usize = 16;

/// Offsets read back from a sidecar that still describes this recording.
///
/// Returns `None` rather than an error on a damaged or unreadable sidecar: it
/// is a derived file, and rescanning always produces the same answer.
fn cached_offsets(path: &Path, sidecar: &Path) -> Option<Vec<(u64, u64)>> {
    if !sidecar_is_current(path, sidecar) {
        return None;
    }
    let bytes = fs::read(sidecar).ok()?;
    let out: Vec<(u64, u64)> = bytes
        .as_chunks::<OFFSET_ENTRY_BYTES>()
        .0
        .iter()
        .map(|chunk| {
            (
                u64::from_le_bytes(chunk[0..8].try_into().unwrap()),
                u64::from_le_bytes(chunk[8..16].try_into().unwrap()),
            )
        })
        .collect();
    let file_len = fs::metadata(path).ok()?.len();
    if !offsets_are_plausible(&out, file_len) {
        return None;
    }
    // A contagem pega a escrita parcial que ainda parece monotona e dentro do
    // arquivo: o `sample_count` do cabecalho diz quantas entradas deveriam ter.
    if let Some(expected) = super::store::read_header(path)
        .and_then(|header| header.get("sample_count").and_then(Value::as_u64))
        .map(|count| count as usize)
    {
        if expected != out.len() {
            return None;
        }
    }
    Some(out)
}

/// Quanto de lixo pode seguir a ultima amostra no arquivo (`]}` e quebra de
/// linha). Serve para reconhecer um sidecar cortado no meio: ali a distancia
/// entre o ultimo `end` e o fim do arquivo e o resto inteiro da gravacao.
const OFFSETS_TAIL_SLACK: u64 = 64;

/// Um sidecar so e confiavel se descreve o arquivo que esta ao lado.
///
/// Sao tres checagens que o mtime nao faz: janela nao invertida (`end > start`,
/// senao `inspect_recording` estoura a subtracao), entradas monotonas e a
/// ultima amostra encostando no fim do arquivo. A ultima e a que pega escrita
/// parcial, o unico defeito que mtime aceita como fresco para sempre.
fn offsets_are_plausible(offsets: &[(u64, u64)], file_len: u64) -> bool {
    let Some(&(_, last_end)) = offsets.last() else {
        return false;
    };
    offsets
        .iter()
        .all(|&(start, end)| start < end && end <= file_len)
        && offsets.windows(2).all(|pair| pair[0].1 <= pair[1].0)
        && file_len.saturating_sub(last_end) <= OFFSETS_TAIL_SLACK
}

pub fn load_offsets(path: &Path) -> io::Result<Vec<(u64, u64)>> {
    let sidecar = offsets_sidecar_path(path);
    if let Some(cached) = cached_offsets(path, &sidecar) {
        return Ok(cached);
    }

    let offsets = scan_sample_offsets_reader(fs::File::open(path)?)?;
    if !offsets.is_empty() {
        let mut bytes = Vec::with_capacity(offsets.len() * OFFSET_ENTRY_BYTES);
        for &(start, end) in &offsets {
            bytes.extend_from_slice(&start.to_le_bytes());
            bytes.extend_from_slice(&end.to_le_bytes());
        }
        // Best-effort: a read-only store still scrubs, it just rescans.
        let _ = crate::atomic_write::write_atomic(&sidecar, bytes);
    }
    Ok(offsets)
}

// qual:allow(test_quality, untested) reason: "prints slices from load_offsets and legacy_inspect_slices, both tested"
pub fn inspect_recording(target: &str, index: usize, window: usize) -> io::Result<()> {
    let (rec_dir, _) = get_config();
    let path = resolve_recording_path(target, &rec_dir)?;
    let (slices, total) = recording_window(&path, index, window)?;
    print_inspect_document(&path, slices, total, index, window)
}

/// Uma janela de amostras de uma gravacao salva, sem carregar o arquivo.
///
/// O replay do TUI usa isto: a lista de processos e a parte cara da amostra, e
/// carregar a gravacao inteira para mostrar a lista de UM instante custava 9,4x
/// o tamanho do arquivo (medido em examples/replay_cost.rs).
pub fn recording_window(
    path: &Path,
    index: usize,
    window: usize,
) -> io::Result<(Vec<Value>, usize)> {
    let offsets = load_offsets(path).unwrap_or_default();
    let total = offsets.len();

    let win = window.max(1);
    let start = index.saturating_sub(win);
    let end = if total > 0 {
        index.saturating_add(win).min(total - 1)
    } else {
        0
    };

    let slices: Vec<Value> = if total > 0 && start <= end && end < total {
        let start_byte = offsets[start].0;
        let end_byte = offsets[end].1;
        // Defence in depth: validation already rejects inverted windows, but a
        // wrapped subtraction here becomes vec![0u8; huge] and aborts.
        let len = end_byte
            .checked_sub(start_byte)
            .and_then(|span| usize::try_from(span).ok())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid offset window: start={start_byte} end={end_byte}"),
                )
            })?;

        let mut f = fs::File::open(path)?;
        f.seek(SeekFrom::Start(start_byte))?;
        let mut chunk = vec![0u8; len];
        f.read_exact(&mut chunk)?;

        let mut json_buf = Vec::with_capacity(len + 2);
        json_buf.push(b'[');
        json_buf.extend_from_slice(&chunk);
        json_buf.push(b']');

        match serde_json::from_slice::<Vec<Value>>(&json_buf) {
            Ok(parsed) => {
                let mut out_slices = Vec::with_capacity(parsed.len());
                for (i, s) in (start..=end).zip(parsed) {
                    let ts = s.get("timestamp").and_then(|v| v.as_str()).unwrap_or("");
                    let procs = process_list(&s)
                        .map(|p| Value::Array(p.clone()))
                        .unwrap_or_else(|| Value::Array(Vec::new()));
                    out_slices.push(serde_json::json!({
                        "index": i,
                        "timestamp": ts,
                        "processes": procs,
                    }));
                }
                out_slices
            }
            Err(_) => legacy_inspect_slices(path, start, end)?,
        }
    } else {
        legacy_inspect_slices(path, start, end)?
    };

    let actual_total = if total > 0 { total } else { slices.len() };
    Ok((slices, actual_total))
}

/// A mesma janela, no formato que a CLI imprime.
// qual:allow(test_quality, untested) reason: "so formata e imprime a janela que recording_window devolve, e essa e testada"
fn print_inspect_document(
    _path: &Path,
    slices: Vec<Value>,
    total: usize,
    index: usize,
    window: usize,
) -> io::Result<()> {
    let win = window.max(1);
    let start = index.saturating_sub(win);
    let end = if total > 0 {
        index.saturating_add(win).min(total - 1)
    } else {
        0
    };
    let out = serde_json::json!({
        "target_index": index,
        "start_index": start,
        "end_index": end,
        "total_samples": total,
        "slices": slices,
    });

    let body = serde_json::to_string(&out).map_err(io::Error::other)?;
    super::write_stdout_line(&body)
}

fn legacy_inspect_slices(path: &Path, start: usize, end: usize) -> io::Result<Vec<Value>> {
    let content = fs::read_to_string(path)?;
    let val: Value = serde_json::from_str(&content)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let samples = val
        .get("samples")
        .and_then(|v| v.as_array())
        .ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "Recording has no samples array")
        })?;

    let mut slices = Vec::new();
    for i in start..=end {
        if let Some(s) = samples.get(i) {
            let ts = s.get("timestamp").and_then(|v| v.as_str()).unwrap_or("");
            let procs = process_list(s)
                .map(|p| Value::Array(p.clone()))
                .unwrap_or_else(|| Value::Array(Vec::new()));
            slices.push(serde_json::json!({
                "index": i,
                "timestamp": ts,
                "processes": procs,
            }));
        }
    }
    Ok(slices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recordings::test_support::{filetime_set, recording_fixture};

    #[test]
    fn test_scan_sample_offsets_basic() {
        let json = br#"{"id":"test","samples":[{"cpu":10},{"cpu":20,"cmd":"test}"},{"cpu":30}]}"#;
        let offsets = scan_sample_offsets(json);
        assert_eq!(offsets.len(), 3);
        assert_eq!(
            &json[offsets[0].0 as usize..offsets[0].1 as usize],
            br#"{"cpu":10}"#
        );
        assert_eq!(
            &json[offsets[1].0 as usize..offsets[1].1 as usize],
            br#"{"cpu":20,"cmd":"test}"}"#
        );
        assert_eq!(
            &json[offsets[2].0 as usize..offsets[2].1 as usize],
            br#"{"cpu":30}"#
        );
    }

    #[test]
    fn test_scan_sample_offsets_empty() {
        let json = br#"{"id":"test","samples":[]}"#;
        let offsets = scan_sample_offsets(json);
        assert!(offsets.is_empty());
    }

    #[test]
    fn load_offsets_writes_a_sidecar_it_can_read_back() {
        let (rec, sidecar) = recording_fixture(
            "sidecar",
            r#"{"id":"t","samples":[{"cpu":10},{"cpu":20},{"cpu":30}]}"#,
        );

        let first = load_offsets(&rec).expect("scan the recording");
        assert_eq!(first.len(), 3);
        assert!(sidecar.exists(), "the scan must cache its offsets");

        // Second call takes the sidecar path and must agree with the scan.
        let second = load_offsets(&rec).expect("read the sidecar");
        assert_eq!(first, second);
    }

    #[test]
    fn load_offsets_ignores_a_sidecar_older_than_the_recording() {
        let (rec, sidecar) = recording_fixture("stale", r#"{"id":"t","samples":[{"cpu":1}]}"#);

        // A sidecar that predates the recording describes a file that has since
        // changed, so its entries would point at the wrong bytes.
        fs::write(&sidecar, vec![0u8; 16]).expect("write stale sidecar");
        let stale_time = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        filetime_set(&sidecar, stale_time);

        let offsets = load_offsets(&rec).expect("rescan the recording");
        assert_eq!(offsets.len(), 1);
        let bytes = fs::read(&rec).expect("read recording");
        assert_eq!(
            &bytes[offsets[0].0 as usize..offsets[0].1 as usize],
            br#"{"cpu":1}"#
        );
    }

    #[test]
    fn legacy_slices_carry_the_index_and_timestamp_of_each_sample() {
        let (rec, _) = recording_fixture(
            "legacy",
            r#"{"samples":[
                {"timestamp":"t0","processes":[{"pid":1}]},
                {"timestamp":"t1","processes":[]},
                {"timestamp":"t2"}
            ]}"#,
        );

        let slices = legacy_inspect_slices(&rec, 1, 5).expect("slice the recording");
        // The range is clamped by what exists, not padded to the requested end.
        assert_eq!(slices.len(), 2);
        assert_eq!(slices[0]["index"], 1);
        assert_eq!(slices[0]["timestamp"], "t1");
        // A sample with no process list still yields an empty array, never null.
        assert_eq!(slices[1]["processes"], serde_json::json!([]));
    }

    #[test]
    fn legacy_slices_reject_a_recording_with_no_samples_array() {
        let (rec, _) = recording_fixture("nosamples", r#"{"id":"t"}"#);

        let err = legacy_inspect_slices(&rec, 0, 1).expect_err("missing samples must fail");
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn legacy_slices_carry_the_process_list_under_either_key() {
        let (rec, _) = recording_fixture(
            "either-key",
            r#"{"samples":[
                {"timestamp":"t0","top_procs":[{"pid":1},{"pid":2}]},
                {"timestamp":"t1","processes":[{"pid":3}]}
            ]}"#,
        );

        let slices = legacy_inspect_slices(&rec, 0, 1).expect("slice the recording");
        assert_eq!(slices[0]["processes"].as_array().expect("array").len(), 2);
        assert_eq!(slices[1]["processes"].as_array().expect("array").len(), 1);
    }

    /// O sidecar e aceito so por mtime, e um arquivo derivado e sempre mais novo
    /// que a fonte. Uma escrita parcial portanto esconde toda amostra depois do
    /// corte para sempre: o mtime diz "fresco" e ninguem reconstroi.
    #[test]
    fn a_truncated_offsets_sidecar_is_rebuilt_instead_of_trusted() {
        let (rec, sidecar) = recording_fixture(
            "truncated-offsets",
            r#"{"sample_count":3,"samples":[{"a":1},{"a":2},{"a":3}]}"#,
        );
        let full = load_offsets(&rec).expect("scan the recording");
        assert_eq!(full.len(), 3, "fixture must expose three samples");

        let bytes = fs::read(&sidecar).expect("read sidecar");
        fs::write(&sidecar, &bytes[..16]).expect("leave one entry behind");

        let offsets = load_offsets(&rec).expect("rescan the recording");
        assert_eq!(
            offsets.len(),
            3,
            "a truncated sidecar must not hide samples"
        );
    }

    /// `end < start` estoura a subtracao em u64 dentro de `inspect_recording` e
    /// vira `vec![0u8; enorme]`. O sidecar precisa ser recusado antes disso.
    #[test]
    fn an_inverted_offsets_sidecar_is_rejected() {
        let (rec, sidecar) = recording_fixture(
            "inverted-offsets",
            r#"{"sample_count":2,"samples":[{"a":1},{"a":2}]}"#,
        );
        let _ = load_offsets(&rec).expect("scan the recording");

        let mut bytes = Vec::new();
        for _ in 0..2 {
            bytes.extend_from_slice(&0x1000u64.to_le_bytes());
            bytes.extend_from_slice(&0u64.to_le_bytes());
        }
        fs::write(&sidecar, bytes).expect("write corrupt sidecar");

        let offsets = load_offsets(&rec).expect("rescan the recording");
        assert!(
            offsets.iter().all(|(start, end)| start < end),
            "an inverted window must never reach inspect_recording"
        );
    }

    /// O scanner conta chaves e respeita string/escape, porque um `cmd` com
    /// `{}` ou com a palavra `samples` dentro e comum (`sh -c`, `find -exec`,
    /// `docker run ... {}`). Um desalinhamento aqui entrega slices errados ao
    /// inspetor sem erro nenhum.
    #[test]
    fn braces_and_quotes_inside_a_command_do_not_shift_the_offsets() {
        let (rec, _) = recording_fixture(
            "braces-in-cmd",
            r#"{"sample_count":2,"samples":[{"cmd":"echo { } \"samples\": x"},{"cmd":"sh -c 'if [ -f a ]; then echo {x}; fi'"}]}"#,
        );

        let offsets = load_offsets(&rec).expect("scan the recording");
        assert_eq!(offsets.len(), 2, "both samples must be found");

        let bytes = fs::read(&rec).expect("read recording");
        let first: Value =
            serde_json::from_slice(&bytes[offsets[0].0 as usize..offsets[0].1 as usize])
                .expect("first slice is one whole sample");
        let second: Value =
            serde_json::from_slice(&bytes[offsets[1].0 as usize..offsets[1].1 as usize])
                .expect("second slice is one whole sample");

        assert_eq!(first["cmd"], "echo { } \"samples\": x");
        assert_eq!(second["cmd"], "sh -c 'if [ -f a ]; then echo {x}; fi'");
    }

    /// Um leitor que entrega um byte por vez forca toda travessia de bloco. Se
    /// o scanner depender de ver `"samples":` ou `{...}` inteiros num chunk, a
    /// varredura em streaming diverge da varredura em memoria.
    struct OneByteAtATime<'a>(&'a [u8]);

    impl std::io::Read for OneByteAtATime<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.0.is_empty() || buf.is_empty() {
                return Ok(0);
            }
            buf[0] = self.0[0];
            self.0 = &self.0[1..];
            Ok(1)
        }
    }

    #[test]
    fn the_streaming_scan_matches_the_in_memory_scan_across_chunk_boundaries() {
        let bytes = br#"{"sample_count":2,"samples":[{"cmd":"a{}b"},{"cmd":"c\"samples\"d"}]}"#;

        let whole = scan_sample_offsets(bytes);
        let streamed = scan_sample_offsets_reader(OneByteAtATime(bytes)).expect("streamed scan");

        assert_eq!(
            streamed, whole,
            "one-byte chunks must not change the result"
        );
        assert_eq!(streamed.len(), 2);
    }
}
