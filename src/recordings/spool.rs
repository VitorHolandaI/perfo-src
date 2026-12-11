//! Gravacao despejada em disco enquanto acontece, em vez de acumulada em RAM.
//!
//! O widget guardava a gravacao inteira como array JS dentro do processo do
//! shell. Medido: 116 KB de RAM por amostra, contra ~16 KB da mesma amostra em
//! JSON. Um span de 24 h sao 86.400 amostras, ou ~10 GB dentro do shell do
//! Omarchy; quando isso estoura nao morre o perfo, morre a sessao grafica.
//!
//! Aqui a gravacao vira um spool NDJSON append-only: uma amostra por linha,
//! escrita conforme chega. `finish` transforma o spool no `rec-*.json` normal
//! em fluxo, sem nunca materializar a gravacao toda. O pico de memoria passa a
//! ser uma amostra, e o limite passa a ser disco: ~1,4 GB para 24 h.

use std::fs;
use std::io::{self, BufRead, BufWriter, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use super::format::{format_duration, local_datetime_strings};
use super::paths::get_config;
use super::store::{prune_recordings, unique_recording_path};
use super::RecordingMetadata;

/// Teto de uma amostra. Uma linha sem fim comeria a RAM que este modulo existe
/// para poupar; a maior amostra medida em gravacao real tem ~22 KB.
const MAX_SAMPLE_BYTES: u64 = 4 * 1024 * 1024;

/// Spool abandonado some depois disso. Uma gravacao viva recebe amostra a cada
/// segundo, entao so sobrevive o spool de um widget que morreu.
const STALE_SPOOL_AGE: std::time::Duration = std::time::Duration::from_secs(6 * 3600);

/// O spool comeca com ponto para nunca aparecer em `record list`, cujo filtro
/// exige prefixo `rec-`.
fn spool_path(rec_dir: &Path, token: &str) -> io::Result<PathBuf> {
    let ok = !token.is_empty()
        && token.len() <= 64
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !ok {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "invalid spool token {token:?}, expected 1-64 chars of [A-Za-z0-9_-] \
                 (it names a file)"
            ),
        ));
    }
    Ok(rec_dir.join(format!(".spool-{token}.ndjson")))
}

/// `read_line` com teto de verdade.
///
/// `BufRead::read_line` ja cresceu o buffer quando se poderia conferir o
/// tamanho, entao uma linha sem fim comeria a RAM antes de ser recusada. Aqui
/// o buffer do leitor e consumido em pedacos e o teto e checado a cada um.
fn read_capped_line(reader: &mut impl BufRead, out: &mut Vec<u8>) -> io::Result<usize> {
    loop {
        let (found, used) = {
            let available = reader.fill_buf()?;
            if available.is_empty() {
                return Ok(out.len());
            }
            match available.iter().position(|b| *b == b'\n') {
                Some(at) => {
                    out.extend_from_slice(&available[..=at]);
                    (true, at + 1)
                }
                None => {
                    out.extend_from_slice(available);
                    (false, available.len())
                }
            }
        };
        reader.consume(used);
        if out.len() as u64 > MAX_SAMPLE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a sample line passed {MAX_SAMPLE_BYTES} bytes"),
            ));
        }
        if found {
            return Ok(out.len());
        }
    }
}

/// Acrescenta ao spool as amostras que chegam pela stdin, uma por linha.
///
/// Cada linha e parseada antes de ser gravada: lixo no spool viraria um
/// `rec-*.json` invalido que so apareceria na hora de reproduzir.
pub fn append_samples(token: Option<&str>) -> io::Result<()> {
    let token =
        token.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing spool token"))?;
    let (rec_dir, _) = get_config();
    let path = spool_path(&rec_dir, token)?;

    let mut file = BufWriter::new(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?,
    );

    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut written = 0usize;
    let mut line = Vec::new();
    loop {
        line.clear();
        if read_capped_line(&mut reader, &mut line)? == 0 {
            break;
        }
        let line = std::str::from_utf8(&line).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("sample {} is not utf-8: {e}", written + 1),
            )
        })?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let sample: Value = serde_json::from_str(trimmed).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("sample {} is not valid JSON: {e}", written + 1),
            )
        })?;
        if !sample.is_object() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("sample {} is not a JSON object", written + 1),
            ));
        }
        serde_json::to_writer(&mut file, &sample).map_err(io::Error::other)?;
        file.write_all(b"\n")?;
        written += 1;
    }

    file.flush()?;
    file.into_inner().map_err(io::Error::other)?.sync_all()?;
    super::write_stdout_line(&format!("{{\"appended\":{written}}}"))
}

/// Fecha o spool num `rec-*.json` normal, em fluxo.
pub fn finish_recording(
    token: Option<&str>,
    dur_secs: u64,
    metric_focus: &str,
) -> io::Result<RecordingMetadata> {
    let token =
        token.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing spool token"))?;
    let (rec_dir, max_recs) = get_config();
    let path = spool_path(&rec_dir, token)?;

    // O cabecalho carrega sample_count antes das amostras, entao a contagem
    // tem que vir antes de escrever. Contar linhas e uma passada barata sobre
    // o arquivo; a alternativa seria segurar a gravacao toda.
    let sample_count = count_samples(&path)?;
    if sample_count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("spool {token:?} has no samples"),
        ));
    }

    let (date_str, time_str, base_id) = local_datetime_strings();
    let (filepath, id_str) = unique_recording_path(&rec_dir, &base_id)?;
    let filename = format!("{id_str}.json");
    let duration_label = format_duration(dur_secs);

    let header = Header {
        id: &id_str,
        filename: &filename,
        date: &date_str,
        time: &time_str,
        duration_seconds: dur_secs,
        duration_label: &duration_label,
        metric_focus,
        sample_count,
    };
    crate::atomic_write::write_atomic_with(&filepath, |out| stream_recording(&path, header, out))?;

    // O spool so sai depois que a gravacao esta no lugar: uma falha entre as
    // duas deixa o spool para uma nova tentativa, em vez de perder tudo.
    let _ = fs::remove_file(&path);
    prune_recordings(&rec_dir, max_recs);

    Ok(RecordingMetadata {
        id: id_str,
        filename,
        path: filepath.to_string_lossy().to_string(),
        date: date_str,
        time: time_str,
        duration: duration_label,
        duration_seconds: dur_secs,
        sample_count,
        metric_focus: metric_focus.to_string(),
    })
}

#[derive(Clone, Copy)]
struct Header<'a> {
    id: &'a str,
    filename: &'a str,
    date: &'a str,
    time: &'a str,
    duration_seconds: u64,
    duration_label: &'a str,
    metric_focus: &'a str,
    sample_count: usize,
}

fn count_samples(path: &Path) -> io::Result<usize> {
    let file = fs::File::open(path)
        .map_err(|e| io::Error::new(e.kind(), format!("cannot read the spool at {path:?}: {e}")))?;
    let mut reader = io::BufReader::new(file);
    let mut count = 0usize;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if !line.trim().is_empty() {
            count += 1;
        }
    }
    Ok(count)
}

/// Escreve o cabecalho e depois copia o spool linha a linha para dentro do
/// array `samples`. O pico de memoria e uma amostra.
fn stream_recording(spool: &Path, header: Header<'_>, out: &mut fs::File) -> io::Result<()> {
    let quote = |text: &str| serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
    let mut writer = BufWriter::new(out);

    write!(
        writer,
        "{{\"id\":{},\"filename\":{},\"date\":{},\"time\":{},\"duration_seconds\":{},\
         \"duration_label\":{},\"metric_focus\":{},\"sample_count\":{},\"samples\":[",
        quote(header.id),
        quote(header.filename),
        quote(header.date),
        quote(header.time),
        header.duration_seconds,
        quote(header.duration_label),
        quote(header.metric_focus),
        header.sample_count,
    )?;

    let mut reader = io::BufReader::new(fs::File::open(spool)?);
    let mut line = String::new();
    let mut first = true;
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !first {
            writer.write_all(b",")?;
        }
        writer.write_all(trimmed.as_bytes())?;
        first = false;
    }

    writer.write_all(b"]}")?;
    writer.flush()
}

/// Joga fora uma gravacao em andamento.
pub fn discard_spool(token: Option<&str>) -> io::Result<()> {
    let token =
        token.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing spool token"))?;
    let (rec_dir, _) = get_config();
    let path = spool_path(&rec_dir, token)?;
    match fs::remove_file(&path) {
        Ok(()) => super::write_stdout_line("{\"discarded\":true}"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            super::write_stdout_line("{\"discarded\":false}")
        }
        Err(e) => Err(e),
    }
}

/// Apaga spool que ninguem vai fechar, do widget que morreu no meio.
pub(super) fn sweep_stale_spools(rec_dir: &Path) {
    let Ok(entries) = fs::read_dir(rec_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with(".spool-") && name.ends_with(".ndjson")) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= STALE_SPOOL_AGE);
        if stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("perfo-spool-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    fn write_spool(dir: &Path, token: &str, samples: usize) -> PathBuf {
        let path = spool_path(dir, token).expect("a valid token");
        let mut file = BufWriter::new(fs::File::create(&path).expect("create spool"));
        for i in 0..samples {
            writeln!(file, r#"{{"timestamp":"t{i}","cpu":{i}}}"#).expect("write sample");
        }
        file.flush().expect("flush");
        path
    }

    /// O arquivo final tem que ser o mesmo que o `save` produz, senao tudo que
    /// le gravacao (timeline, inspect, export) quebra de um jeito que so
    /// aparece na hora de reproduzir.
    #[test]
    fn a_streamed_recording_parses_as_the_normal_payload() {
        let dir = scratch("stream");
        let spool = write_spool(&dir, "tok", 3);
        let out = dir.join("rec-20261209-120000.json");

        let header = Header {
            id: "rec-20261209-120000",
            filename: "rec-20261209-120000.json",
            date: "2026-12-09",
            time: "12:00:00",
            duration_seconds: 3,
            duration_label: "3s",
            metric_focus: "ALL",
            sample_count: 3,
        };
        crate::atomic_write::write_atomic_with(&out, |f| stream_recording(&spool, header, f))
            .expect("stream the recording");

        let raw = fs::read_to_string(&out).expect("read it back");
        let payload: crate::recordings::RecordingPayload =
            serde_json::from_str(&raw).expect("it parses as a recording payload");
        assert_eq!(payload.sample_count, 3);
        let samples = payload.samples.as_array().expect("samples is an array");
        assert_eq!(samples.len(), 3);
        assert_eq!(samples[0]["timestamp"], "t0");
        assert_eq!(samples[2]["cpu"], 2);

        let _ = fs::remove_dir_all(&dir);
    }

    /// Linha em branco no spool nao pode virar virgula solta no array.
    #[test]
    fn blank_lines_in_the_spool_do_not_break_the_json() {
        let dir = scratch("blank");
        let path = spool_path(&dir, "tok").expect("a valid token");
        fs::write(&path, "{\"a\":1}\n\n\n{\"a\":2}\n\n").expect("write spool");
        assert_eq!(count_samples(&path).expect("count"), 2);

        let out = dir.join("rec.json");
        let header = Header {
            id: "rec",
            filename: "rec.json",
            date: "d",
            time: "t",
            duration_seconds: 2,
            duration_label: "2s",
            metric_focus: "ALL",
            sample_count: 2,
        };
        crate::atomic_write::write_atomic_with(&out, |f| stream_recording(&path, header, f))
            .expect("stream");
        let value: Value =
            serde_json::from_str(&fs::read_to_string(&out).expect("read")).expect("valid json");
        assert_eq!(value["samples"].as_array().expect("array").len(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    /// O token nomeia um arquivo, entao ele vem do widget e e entrada nao
    /// confiavel como qualquer outra.
    #[test]
    fn a_spool_token_cannot_name_a_file_outside_the_directory() {
        let dir = scratch("token");
        for bad in [
            "../escape",
            "a/b",
            "",
            ".",
            "..",
            "tok;rm",
            "tok ",
            &"x".repeat(65),
        ] {
            assert!(
                spool_path(&dir, bad).is_err(),
                "{bad:?} must be refused as a spool token"
            );
        }
        let ok = spool_path(&dir, "session-1_A").expect("a plain token");
        assert_eq!(ok.file_name().expect("name"), ".spool-session-1_A.ndjson");
        // Ponto na frente: `record list` exige prefixo `rec-`, entao um spool
        // nunca aparece como gravacao.
        assert!(ok
            .file_name()
            .expect("name")
            .to_string_lossy()
            .starts_with('.'));

        let _ = fs::remove_dir_all(&dir);
    }
}
