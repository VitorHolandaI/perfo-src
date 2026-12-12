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
use std::io::{self, BufRead, BufWriter, Seek, Write};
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

/// Indice de bytes do spool: um u64 little-endian por amostra, o offset onde a
/// linha dela comeca. Sem ele, ler a amostra 20.000 custaria varrer o arquivo
/// inteiro, que e exatamente o que este modulo existe para evitar.
fn index_path(rec_dir: &Path, token: &str) -> io::Result<PathBuf> {
    let spool = spool_path(rec_dir, token)?;
    Ok(spool.with_extension("idx"))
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
// qual:allow(test_quality, untested) reason: "resolve a config e a stdin reais; o append e exercitado em append_samples_in"
pub fn append_samples(token: Option<&str>) -> io::Result<()> {
    let token = require_token(token)?;
    let (rec_dir, _) = get_config();
    let written = append_samples_in(&rec_dir, token, &mut io::stdin().lock())?;
    super::write_stdout_line(&format!("{{\"appended\":{written}}}"))
}

/// O mesmo append com o diretorio e o leitor injetados, que e o que os testes
/// exercitam: `append_samples` so resolve a configuracao e a stdin reais.
pub(super) fn append_samples_in(
    rec_dir: &Path,
    token: &str,
    reader: &mut impl BufRead,
) -> io::Result<usize> {
    let path = spool_path(rec_dir, token)?;

    let mut offset = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let mut file = BufWriter::new(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?,
    );
    let mut index = BufWriter::new(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(index_path(rec_dir, token)?)?,
    );

    let mut written = 0usize;
    let mut line = Vec::new();
    loop {
        line.clear();
        if read_capped_line(reader, &mut line)? == 0 {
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
        index.write_all(&offset.to_le_bytes())?;
        let compact = serde_json::to_vec(&sample).map_err(io::Error::other)?;
        file.write_all(&compact)?;
        file.write_all(b"\n")?;
        offset += compact.len() as u64 + 1;
        written += 1;
    }

    file.flush()?;
    file.into_inner().map_err(io::Error::other)?.sync_all()?;
    index.flush()?;
    index.into_inner().map_err(io::Error::other)?.sync_all()?;
    Ok(written)
}

/// Fecha o spool num `rec-*.json` normal, em fluxo.
// qual:allow(test_quality, untested) reason: "resolve a config real; o fecho e exercitado em finish_recording_in"
pub fn finish_recording(
    token: Option<&str>,
    dur_secs: u64,
    metric_focus: &str,
) -> io::Result<RecordingMetadata> {
    let token = require_token(token)?;
    let (rec_dir, max_recs) = get_config();
    finish_recording_in(&rec_dir, max_recs, token, dur_secs, metric_focus)
}

pub(super) fn finish_recording_in(
    rec_dir: &Path,
    max_recs: usize,
    token: &str,
    dur_secs: u64,
    metric_focus: &str,
) -> io::Result<RecordingMetadata> {
    let path = spool_path(rec_dir, token)?;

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
    let (filepath, id_str) = unique_recording_path(rec_dir, &base_id)?;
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
    let _ = index_path(rec_dir, token).map(fs::remove_file);
    prune_recordings(rec_dir, max_recs);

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

/// Uma janela de amostras do spool, no mesmo formato que `record inspect`
/// devolve, para o consumidor no widget nao precisar saber de onde veio.
///
/// A lista de processos e a parte cara da amostra (medido: 116 KB em RAM
/// contra 231 bytes da serie de numeros), entao e ela que fica no disco e vem
/// por janela enquanto o usuario navega.
// qual:allow(test_quality, untested) reason: "resolve a config e imprime; a janela e exercitada em window_from_spool_in"
pub fn window_from_spool(token: Option<&str>, index: usize, win: usize) -> io::Result<()> {
    let token = require_token(token)?;
    let (rec_dir, _) = get_config();
    let document = window_from_spool_in(&rec_dir, token, index, win)?;
    super::write_stdout_line(&serde_json::to_string(&document).map_err(io::Error::other)?)
}

pub(super) fn window_from_spool_in(
    rec_dir: &Path,
    token: &str,
    index: usize,
    win: usize,
) -> io::Result<Value> {
    let spool = spool_path(rec_dir, token)?;
    let offsets = read_index(&index_path(rec_dir, token)?)?;

    let mut slices = Vec::new();
    if !offsets.is_empty() {
        let win = win.max(1);
        let start = index.saturating_sub(win);
        let end = index.saturating_add(win).min(offsets.len() - 1);
        let mut file = io::BufReader::new(fs::File::open(&spool)?);
        for (position, &offset) in offsets.iter().enumerate().take(end + 1).skip(start) {
            file.seek(io::SeekFrom::Start(offset))?;
            let mut line = Vec::new();
            read_capped_line(&mut file, &mut line)?;
            let Ok(sample) = serde_json::from_slice::<Value>(&line) else {
                // Uma amostra ilegivel nao pode derrubar a janela inteira: o
                // spool esta sendo escrito agora, e a ultima linha pode estar
                // pela metade.
                continue;
            };
            slices.push(serde_json::json!({
                "index": position,
                "timestamp": sample.get("timestamp").and_then(|v| v.as_str()).unwrap_or(""),
                "processes": sample.get("processes").cloned().unwrap_or(Value::Array(Vec::new())),
            }));
        }
    }

    Ok(serde_json::json!({
        "end_index": offsets.len().saturating_sub(1),
        "sample_count": offsets.len(),
        "slices": slices,
    }))
}

fn read_index(path: &Path) -> io::Result<Vec<u64>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        // Nenhuma amostra ainda nao e erro: a gravacao acabou de comecar.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    Ok(bytes
        .as_chunks::<8>()
        .0
        .iter()
        .map(|chunk| u64::from_le_bytes(*chunk))
        .collect())
}

/// Escritor de spool com estado, para quem grava dentro do proprio processo.
///
/// O widget fala com o spool pela CLI (`record append`), um processo por lote.
/// O TUI esta no mesmo crate, entao mantem o arquivo aberto e escreve a
/// amostra assim que ela existe. O custo de memoria e uma amostra, nao a
/// gravacao: era o `Vec<HistorySample>` inteiro mais a copia em `Value` que o
/// `serde_json::to_value` fazia no fim, e e por isso que o TUI tinha teto de
/// duracao.
///
/// ```no_run
/// # use perfo::recordings::spool::SpoolWriter;
/// let mut spool = SpoolWriter::create("sessao-1")?;
/// spool.push(&serde_json::json!({"timestamp": "12:00:00", "cpu": 3.0}))?;
/// let meta = spool.finish(1, "ALL @30p")?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct SpoolWriter {
    rec_dir: PathBuf,
    max_recs: usize,
    token: String,
    samples: BufWriter<fs::File>,
    index: BufWriter<fs::File>,
    offset: u64,
    written: usize,
}

impl SpoolWriter {
    /// Abre um spool novo. O token nomeia o arquivo e segue a mesma regra do
    /// caminho pela CLI.
    pub fn create(token: &str) -> io::Result<Self> {
        let (rec_dir, max_recs) = get_config();
        Self::create_in(&rec_dir, max_recs, token)
    }

    pub fn create_in(rec_dir: &Path, max_recs: usize, token: &str) -> io::Result<Self> {
        let path = spool_path(rec_dir, token)?;
        // Uma gravacao nova nunca continua a anterior: um spool deixado para
        // tras por uma queda viraria amostra fantasma no inicio desta.
        let _ = fs::remove_file(&path);
        let index = index_path(rec_dir, token)?;
        let _ = fs::remove_file(&index);
        Ok(Self {
            rec_dir: rec_dir.to_path_buf(),
            max_recs,
            token: token.to_string(),
            samples: BufWriter::new(fs::File::create(&path)?),
            index: BufWriter::new(fs::File::create(&index)?),
            offset: 0,
            written: 0,
        })
    }

    /// Acrescenta uma amostra. Erro de escrita sobe: uma gravacao que perdeu
    /// amostra em silencio e pior que uma que parou e disse.
    pub fn push(&mut self, sample: &Value) -> io::Result<()> {
        let line = serde_json::to_vec(sample).map_err(io::Error::other)?;
        self.index.write_all(&self.offset.to_le_bytes())?;
        self.samples.write_all(&line)?;
        self.samples.write_all(b"\n")?;
        self.offset += line.len() as u64 + 1;
        self.written += 1;
        // Esvaziar os dois a cada amostra, e nao deixar o BufWriter decidir.
        // O indice escreve 8 bytes por amostra, entao ele nunca enchia os 8 KB
        // do buffer: numa gravacao de 150 amostras o .ndjson ja tinha 2,4 MB e
        // o .idx tinha ZERO. Isso deixava `record window` cego numa gravacao
        // viva e fazia uma queda do processo levar o indice inteiro.
        //
        // A 1 amostra por segundo o buffer nao estava comprando nada mesmo.
        // flush, nao sync_all: isto e para outro processo conseguir ler e para
        // sobreviver a uma queda do processo, nao a falta de luz.
        self.samples.flush()?;
        self.index.flush()
    }

    pub fn sample_count(&self) -> usize {
        self.written
    }

    /// Fecha o spool num `rec-*.json` normal.
    pub fn finish(mut self, dur_secs: u64, metric_focus: &str) -> io::Result<RecordingMetadata> {
        self.samples.flush()?;
        self.index.flush()?;
        finish_recording_in(
            &self.rec_dir,
            self.max_recs,
            &self.token,
            dur_secs,
            metric_focus,
        )
    }

    /// Joga fora a gravacao em andamento.
    pub fn discard(self) -> io::Result<bool> {
        discard_spool_in(&self.rec_dir, &self.token)
    }
}

/// Joga fora uma gravacao em andamento.
// qual:allow(test_quality, untested) reason: "resolve a config e imprime; o descarte e exercitado em discard_spool_in"
pub fn discard_spool(token: Option<&str>) -> io::Result<()> {
    let token = require_token(token)?;
    let (rec_dir, _) = get_config();
    let discarded = discard_spool_in(&rec_dir, token)?;
    super::write_stdout_line(&format!("{{\"discarded\":{discarded}}}"))
}

pub(super) fn discard_spool_in(rec_dir: &Path, token: &str) -> io::Result<bool> {
    let path = spool_path(rec_dir, token)?;
    let _ = index_path(rec_dir, token).map(fs::remove_file);
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn require_token(token: Option<&str>) -> io::Result<&str> {
    token.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Missing spool token"))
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
        let is_spool =
            name.starts_with(".spool-") && (name.ends_with(".ndjson") || name.ends_with(".idx"));
        if !is_spool {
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

    /// O indice e o que torna a janela barata: sem ele, ler a amostra 30.000
    /// custaria varrer o arquivo inteiro.
    #[test]
    fn the_index_points_at_the_start_of_every_sample() {
        let dir = scratch("index");
        let spool = spool_path(&dir, "tok").expect("token");
        let idx = index_path(&dir, "tok").expect("token");

        let lines = ["{\"a\":1}", "{\"a\":22}", "{\"a\":333}"];
        let mut body = String::new();
        let mut offsets = Vec::new();
        for line in lines {
            offsets.push(body.len() as u64);
            body.push_str(line);
            body.push('\n');
        }
        fs::write(&spool, &body).expect("write spool");
        let mut raw = Vec::new();
        for offset in &offsets {
            raw.extend_from_slice(&offset.to_le_bytes());
        }
        fs::write(&idx, raw).expect("write index");

        assert_eq!(read_index(&idx).expect("read index"), offsets);

        // Um indice que nao existe ainda nao e erro: a gravacao acabou de
        // comecar e nenhuma amostra chegou.
        assert_eq!(
            read_index(&dir.join("nao-existe.idx")).expect("absent index"),
            Vec::<u64>::new()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// A gravacao inteira pelo caminho que o widget usa: append em lotes,
    /// depois finish. E o unico teste que prova que as duas metades casam.
    #[test]
    fn append_then_finish_produces_a_normal_recording() {
        let dir = scratch("roundtrip");

        let lote1 = b"{\"timestamp\":\"t0\",\"cpu\":1,\"processes\":[{\"name\":\"a\"}]}\n                      {\"timestamp\":\"t1\",\"cpu\":2,\"processes\":[]}\n"
            .to_vec();
        let escritas = append_samples_in(&dir, "tok", &mut &lote1[..]).expect("primeiro lote");
        assert_eq!(escritas, 2, "o append devolveu a contagem errada");

        // Segundo lote: o append e append de verdade, nao sobrescreve.
        let lote2 = b"{\"timestamp\":\"t2\",\"cpu\":3}\n".to_vec();
        append_samples_in(&dir, "tok", &mut &lote2[..]).expect("segundo lote");

        let meta = finish_recording_in(&dir, 10, "tok", 3, "ALL").expect("fecha a gravacao");
        assert_eq!(
            meta.sample_count, 3,
            "o fecho perdeu amostra entre os lotes"
        );

        let raw = fs::read_to_string(dir.join(&meta.filename)).expect("le a gravacao");
        let payload: crate::recordings::RecordingPayload =
            serde_json::from_str(&raw).expect("a gravacao parseia como payload normal");
        let samples = payload.samples.as_array().expect("samples e array");
        assert_eq!(samples.len(), 3);
        assert_eq!(samples[0]["timestamp"], "t0");
        assert_eq!(
            samples[2]["timestamp"], "t2",
            "a ordem dos lotes nao se manteve"
        );

        // O spool e o indice nao podem ficar para tras ocupando disco.
        assert!(
            !spool_path(&dir, "tok").expect("token").exists(),
            "o spool sobreviveu ao fecho"
        );
        assert!(
            !index_path(&dir, "tok").expect("token").exists(),
            "o indice sobreviveu ao fecho"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// Lixo na stdin tem que parar no append, e nao virar um rec-*.json
    /// invalido que so aparece quebrado na hora de reproduzir.
    #[test]
    fn append_refuses_a_sample_that_is_not_a_json_object() {
        let dir = scratch("garbage");

        let erro = append_samples_in(&dir, "tok", &mut &b"isto-nao-e-json\n"[..])
            .expect_err("lixo deveria ser recusado");
        assert_eq!(erro.kind(), io::ErrorKind::InvalidData);
        assert!(
            erro.to_string().contains("sample 1"),
            "a mensagem nao diz qual amostra falhou: {erro}"
        );

        // Um array nao e uma amostra, mesmo sendo JSON valido.
        let erro = append_samples_in(&dir, "tok", &mut &b"[1,2,3]\n"[..])
            .expect_err("array deveria ser recusado");
        assert!(erro.to_string().contains("not a JSON object"), "{erro}");

        let _ = fs::remove_dir_all(&dir);
    }

    /// O teto por linha e o que impede uma unica linha sem fim de comer a RAM
    /// que este modulo existe para poupar. `BufRead::read_line` ja teria
    /// crescido o buffer antes de dar para conferir, por isso o teto e checado
    /// enquanto a linha e lida.
    #[test]
    fn a_single_endless_line_is_refused_instead_of_eating_memory() {
        let mut gigante = vec![b'x'; (MAX_SAMPLE_BYTES + 10) as usize];
        gigante.push(b'\n');
        let mut out = Vec::new();
        let erro = read_capped_line(&mut &gigante[..], &mut out)
            .expect_err("uma linha acima do teto deveria ser recusada");
        assert_eq!(erro.kind(), io::ErrorKind::InvalidData);
        assert!(
            (out.len() as u64) < MAX_SAMPLE_BYTES + gigante.len() as u64,
            "o buffer cresceu sem limite antes da recusa"
        );

        // Uma linha normal passa inteira, com o \n, e a seguinte continua
        // legivel: o leitor nao pode comer o que nao e dele.
        let mut out = Vec::new();
        let mut entrada = &b"{\"a\":1}\n{\"a\":2}\n"[..];
        assert_eq!(
            read_capped_line(&mut entrada, &mut out).expect("primeira linha"),
            8
        );
        assert_eq!(out, b"{\"a\":1}\n");
        out.clear();
        read_capped_line(&mut entrada, &mut out).expect("segunda linha");
        assert_eq!(out, b"{\"a\":2}\n");

        // Fim de arquivo e 0, nao erro.
        out.clear();
        assert_eq!(read_capped_line(&mut entrada, &mut out).expect("eof"), 0);

        let _ = out;
    }

    /// A janela e o que o scrub le enquanto a gravacao acontece.
    #[test]
    fn the_window_clamps_to_the_samples_that_exist() {
        let dir = scratch("window");
        let mut entrada = Vec::new();
        for i in 0..10 {
            entrada.extend_from_slice(
                format!("{{\"timestamp\":\"t{i}\",\"processes\":[{{\"name\":\"p{i}\"}}]}}\n")
                    .as_bytes(),
            );
        }
        append_samples_in(&dir, "tok", &mut &entrada[..]).expect("enche o spool");

        let doc = window_from_spool_in(&dir, "tok", 5, 2).expect("janela no meio");
        assert_eq!(doc["sample_count"], 10);
        let slices = doc["slices"].as_array().expect("slices e array");
        assert_eq!(slices.len(), 5, "janela de 2 em volta de 5 sao 5 fatias");
        assert_eq!(slices[0]["index"], 3);
        assert_eq!(slices[4]["index"], 7);
        assert_eq!(slices[0]["processes"][0]["name"], "p3");

        // Nas pontas a janela encurta em vez de estourar.
        let inicio = window_from_spool_in(&dir, "tok", 0, 3).expect("janela no inicio");
        assert_eq!(inicio["slices"][0]["index"], 0);
        let fim = window_from_spool_in(&dir, "tok", 9, 3).expect("janela no fim");
        let ultimas = fim["slices"].as_array().expect("array");
        assert_eq!(ultimas[ultimas.len() - 1]["index"], 9);

        // Indice muito acima do que existe nao pode panicar nem inventar fatia.
        let longe = window_from_spool_in(&dir, "tok", 9999, 2).expect("indice fora da faixa");
        assert_eq!(longe["sample_count"], 10);

        // Gravacao que acabou de comecar: sem indice ainda, janela vazia e nao
        // erro.
        let vazia = window_from_spool_in(&dir, "ainda-nada", 0, 5).expect("spool inexistente");
        assert_eq!(vazia["sample_count"], 0);
        assert_eq!(vazia["slices"].as_array().expect("array").len(), 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn discard_removes_the_spool_and_says_whether_there_was_one() {
        let dir = scratch("discard");
        append_samples_in(&dir, "tok", &mut &b"{\"a\":1}\n"[..]).expect("cria o spool");
        assert!(spool_path(&dir, "tok").expect("token").exists());

        assert!(
            discard_spool_in(&dir, "tok").expect("joga fora"),
            "discard deveria dizer que havia spool"
        );
        assert!(!spool_path(&dir, "tok").expect("token").exists());
        assert!(!index_path(&dir, "tok").expect("token").exists());

        // Jogar fora o que nao existe nao e erro: o widget pode pedir isso
        // depois de uma gravacao que nunca escreveu amostra.
        assert!(
            !discard_spool_in(&dir, "tok").expect("segundo discard"),
            "discard deveria dizer que nao havia nada"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// Spool de widget que morreu no meio nao pode ficar para sempre, e spool
    /// de gravacao viva nao pode ser varrido debaixo dela.
    #[test]
    fn the_sweep_takes_abandoned_spools_and_spares_fresh_ones() {
        let dir = scratch("sweep");
        append_samples_in(&dir, "velho", &mut &b"{\"a\":1}\n"[..]).expect("spool velho");
        append_samples_in(&dir, "novo", &mut &b"{\"a\":1}\n"[..]).expect("spool novo");

        let velho = spool_path(&dir, "velho").expect("token");
        let antigo =
            std::time::SystemTime::now() - STALE_SPOOL_AGE - std::time::Duration::from_secs(60);
        let antigo = fs::FileTimes::new().set_modified(antigo);
        fs::File::options()
            .write(true)
            .open(&velho)
            .expect("abre o spool velho")
            .set_times(antigo)
            .expect("envelhece o spool");

        sweep_stale_spools(&dir);

        assert!(
            !velho.exists(),
            "o spool abandonado deveria ter sido varrido"
        );
        assert!(
            spool_path(&dir, "novo").expect("token").exists(),
            "o sweep levou o spool de uma gravacao viva"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// O indice tem que ser legivel ENQUANTO a gravacao acontece, senao o
    /// scrub ao vivo le do disco e nao acha nada. Numa gravacao real de 150
    /// amostras o .ndjson tinha 2,4 MB e o .idx tinha zero byte, porque 8
    /// bytes por amostra nunca enchiam o buffer de 8 KB do BufWriter.
    #[test]
    fn the_index_is_readable_while_the_recording_is_still_running() {
        let dir = scratch("live-index");
        let mut spool = SpoolWriter::create_in(&dir, 10, "viva").expect("abre o spool");

        for i in 0..3 {
            spool
                .push(&serde_json::json!({
                    "timestamp": format!("t{i}"),
                    "processes": [{"name": format!("p{i}")}]
                }))
                .expect("escreve a amostra");
        }

        // Sem finish: a gravacao ainda esta acontecendo.
        let offsets = read_index(&index_path(&dir, "viva").expect("token")).expect("le o indice");
        assert_eq!(
            offsets.len(),
            3,
            "o indice nao acompanhou as amostras ja escritas"
        );

        // E a janela, que e o que o scrub usa, tem que enxergar as tres.
        let doc = window_from_spool_in(&dir, "viva", 1, 5).expect("janela");
        assert_eq!(doc["sample_count"], 3);
        let slices = doc["slices"].as_array().expect("array");
        assert_eq!(slices.len(), 3, "a janela nao viu a gravacao em andamento");
        assert_eq!(slices[2]["processes"][0]["name"], "p2");

        let meta = spool.finish(3, "ALL").expect("fecha");
        assert_eq!(meta.sample_count, 3);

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
        // Token ausente tem que ser erro com nome, nao unwrap num None.
        let erro = require_token(None).expect_err("sem token deveria falhar");
        assert_eq!(erro.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(require_token(Some("tok")).expect("com token"), "tok");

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
