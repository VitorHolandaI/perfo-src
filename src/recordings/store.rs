//! Reading, writing, listing and deleting the recording files.

use serde_json::Value;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::format::{format_duration, local_datetime_strings};
use super::paths::{get_config, get_home_dir, is_inside, recording_path_for};
use super::{RecordingMetadata, RecordingPayload};

/// Idade a partir da qual um `.tmp` irmao e considerado orfao. Uma escrita
/// viva e muito mais nova; o arquivo so sobrevive quando o processo e morto
/// entre escrever e renomear, que e justamente o caso sem cleanup possivel.
const STALE_TEMP_AGE: std::time::Duration = std::time::Duration::from_secs(3600);

/// Remove temporarios orfaos de `write_atomic`. Eles nunca aparecem em
/// `record list` (o filtro exige `rec-*.json`), mas ocupam o tamanho inteiro da
/// gravacao que estavam escrevendo.
fn sweep_stale_temps(rec_dir: &Path) {
    let Ok(entries) = fs::read_dir(rec_dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        // So os temporarios com a forma que `write_atomic` cria. Apagar
        // qualquer `*.tmp` alcancaria um arquivo de outro programa quando
        // PERFO_RECORDINGS_DIR aponta para uma pasta compartilhada.
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !(name.starts_with(".rec-") && name.ends_with(".tmp")) {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= STALE_TEMP_AGE);
        if stale {
            let _ = fs::remove_file(&path);
        }
    }
}

/// Chave de rotacao de um nome de gravacao: (base, desempate).
///
/// A ordem e por nome porque o id ja carrega data e hora. Mas o sufixo de
/// colisao de mesmo segundo quebra isso sozinho: `-` e 0x2D e `.` e 0x2E,
/// entao `rec-X-1.json` ordena ABAIXO de `rec-X.json`, e a rotacao tratava a
/// gravacao mais nova como a mais velha e a apagava primeiro.
fn rotation_key(file_name: &str) -> (String, u64) {
    let stem = file_name.strip_suffix(".json").unwrap_or(file_name);
    match stem.rsplit_once('-') {
        Some((base, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => {
            // So e desempate quando o que sobra ainda parece um id completo;
            // `rec-20261209-120000` tambem termina em digitos.
            if base.len() > "rec-00000000".len() && base.contains('-') {
                match tail.parse::<u64>() {
                    Ok(suffix) => (base.to_string(), suffix),
                    Err(_) => (stem.to_string(), 0),
                }
            } else {
                (stem.to_string(), 0)
            }
        }
        _ => (stem.to_string(), 0),
    }
}

fn rotation_key_of(path: &Path) -> (String, u64) {
    rotation_key(&path.file_name().unwrap_or_default().to_string_lossy())
}

pub fn prune_recordings(rec_dir: &Path, max_recs: usize) {
    sweep_stale_temps(rec_dir);
    if let Ok(entries) = fs::read_dir(rec_dir) {
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|s| {
                            s.starts_with("rec-")
                                && s.ends_with(".json")
                                && !s.ends_with(".timeline.json")
                        })
                        .unwrap_or(false)
            })
            .collect();

        // Sort descending by name (rec-YYYYMMDD-HHMMSS.json) which is chronological
        files.sort_by_key(|b| std::cmp::Reverse(rotation_key_of(b)));

        if files.len() > max_recs {
            for f in &files[max_recs..] {
                let _ = fs::remove_file(f);
                let mut p = f.clone();
                let stem = p
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("rec")
                    .to_string();
                p.set_file_name(format!("{}.timeline.json", stem));
                let _ = fs::remove_file(&p);
                p.set_file_name(format!("{}.offsets.bin", stem));
                let _ = fs::remove_file(&p);
            }
        }
    }

    sweep_orphan_sidecars(rec_dir);
    super::spool::sweep_stale_spools(rec_dir);
}

/// Remove sidecar cuja gravacao nao existe mais.
///
/// A poda acima so apaga os sidecars das gravacoes que ela encontrou. Um
/// sidecar escrito depois que a gravacao foi apagada, ou podado enquanto o
/// `record timeline` ainda estava escrevendo, nao tinha ninguem para limpa-lo
/// e ficava ocupando o tamanho da gravacao para sempre.
fn sweep_orphan_sidecars(rec_dir: &Path) {
    let Ok(entries) = fs::read_dir(rec_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(base) = name
            .strip_suffix(".timeline.json")
            .or_else(|| name.strip_suffix(".offsets.bin"))
        else {
            continue;
        };
        if !base.starts_with("rec-") {
            continue;
        }
        if !rec_dir.join(format!("{base}.json")).exists() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Cabecalho da gravacao sem as amostras, lido dos primeiros 4 KiB.
///
/// Cai para o arquivo inteiro quando o `samples` nao aparece no primeiro bloco
/// (formato antigo, JSON indentado a mao). O caminho normal nunca carrega os
/// megabytes de amostras so para saber o `sample_count`.
pub(super) fn read_header(path: &Path) -> Option<Value> {
    let from_block = (|| {
        let mut file = fs::File::open(path).ok()?;
        let mut buf = [0u8; 4096];
        let n = file.read(&mut buf).unwrap_or(0);
        if n == 0 {
            return None;
        }
        let pos = buf[..n].windows(10).position(|w| w == b"\"samples\":")?;
        let mut header_str = String::from_utf8_lossy(&buf[..pos]).to_string();
        header_str.push_str("\"samples\":[]}");
        serde_json::from_str(&header_str).ok()
    })();
    from_block.or_else(|| {
        let data_str = fs::read_to_string(path).ok()?;
        serde_json::from_str(&data_str).ok()
    })
}

fn read_recording_metadata(path: &Path) -> Option<RecordingMetadata> {
    let val: Value = read_header(path)?;

    let id = val
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let filename = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_string();
    let path_str = path.to_string_lossy().to_string();
    let date = val
        .get("date")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let time = val
        .get("time")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let dur_secs = val
        .get("duration_seconds")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let duration = val
        .get("duration_label")
        .and_then(|v| v.as_str())
        .map(String::from)
        .unwrap_or_else(|| format_duration(dur_secs));
    let sample_count = val
        .get("sample_count")
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
        .unwrap_or(0);
    let metric_focus = val
        .get("metric_focus")
        .and_then(|v| v.as_str())
        .unwrap_or("ALL")
        .to_string();

    Some(RecordingMetadata {
        id,
        filename,
        path: path_str,
        date,
        time,
        duration,
        duration_seconds: dur_secs,
        sample_count,
        metric_focus,
    })
}

pub fn get_recordings_list() -> Vec<RecordingMetadata> {
    let (rec_dir, max_recs) = get_config();
    prune_recordings(&rec_dir, max_recs);

    let mut out = Vec::new();
    if let Ok(entries) = fs::read_dir(&rec_dir) {
        let mut files: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|n| n.to_str())
                        .map(|s| {
                            s.starts_with("rec-")
                                && s.ends_with(".json")
                                && !s.ends_with(".timeline.json")
                        })
                        .unwrap_or(false)
            })
            .collect();

        files.sort_by_key(|b| std::cmp::Reverse(rotation_key_of(b)));

        for f in files.into_iter().take(max_recs) {
            if let Some(meta) = read_recording_metadata(&f) {
                out.push(meta);
            }
        }
    }
    out
}

// qual:allow(test_quality, untested) reason: "prints get_recordings_list(); the rotation it applies is covered by the prune tests"
pub fn list_recordings() -> io::Result<()> {
    let out = get_recordings_list();
    let json_str = serde_json::to_string(&out).map_err(io::Error::other)?;
    super::write_stdout_line(&json_str)
}

// qual:allow(test_quality, untested) reason: "resolve a config e delega para save_session_data_in, que e testado; desde o spool so o record save da CLI passa por aqui"
pub fn save_session_data(
    samples: Value,
    dur_secs: u64,
    metric_focus: &str,
) -> io::Result<RecordingMetadata> {
    let (rec_dir, max_recs) = get_config();
    save_session_data_in(&rec_dir, max_recs, samples, dur_secs, metric_focus)
}

/// Nome livre para a sessao. O id tem resolucao de 1 segundo, e duas gravacoes
/// salvas no mesmo segundo (parar e comecar de novo dentro dele) recebiam o
/// mesmo nome: a segunda escrevia por cima da primeira.
/// Reserva um nome livre criando o arquivo com O_EXCL.
///
/// Checar `exists()` e so depois escrever deixava uma janela entre as duas
/// coisas: dois `perfo` salvando no mesmo segundo escolhiam o mesmo nome e o
/// segundo rename apagava a gravacao do primeiro em silencio. `create_new`
/// resolve a disputa no kernel.
pub(super) fn unique_recording_path(
    rec_dir: &Path,
    base_id: &str,
) -> io::Result<(PathBuf, String)> {
    let mut candidate = base_id.to_string();
    let mut suffix = 1u32;
    loop {
        let path = rec_dir.join(format!("{candidate}.json"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok((path, candidate)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                candidate = format!("{base_id}-{suffix}");
                suffix += 1;
                if suffix > 1000 {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        format!("no free recording name for {base_id:?} after 1000 tries"),
                    ));
                }
            }
            Err(e) => return Err(e),
        }
    }
}

fn save_session_data_in(
    rec_dir: &Path,
    max_recs: usize,
    samples: Value,
    dur_secs: u64,
    metric_focus: &str,
) -> io::Result<RecordingMetadata> {
    let (date_str, time_str, base_id) = local_datetime_strings();
    let (filepath, id_str) = unique_recording_path(rec_dir, &base_id)?;
    let filename = format!("{}.json", id_str);

    let sample_count = samples.as_array().map(|a| a.len()).unwrap_or(0);
    let duration_label = format_duration(dur_secs);

    let record_obj = RecordingPayload {
        id: id_str.clone(),
        filename: filename.clone(),
        date: date_str.clone(),
        time: time_str.clone(),
        duration_seconds: dur_secs,
        duration_label: duration_label.clone(),
        metric_focus: metric_focus.to_string(),
        sample_count,
        samples,
    };

    let file_str = serde_json::to_string(&record_obj).map_err(io::Error::other)?;
    // A rename leaves the previous session (or nothing) until the new file is
    // complete; a kill mid-write no longer files a truncated session as valid.
    crate::atomic_write::write_atomic(&filepath, file_str)?;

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

/// Separa `samples` do payload, movendo em vez de clonar.
///
/// Recusa lista vazia: `record save` aceitava `{}` e gravava uma sessao de zero
/// amostras que o menu do widget listava como qualquer outra. O `.take()` evita
/// a segunda arvore inteira que o `.cloned()` construia antes de escrever.
fn take_samples(payload: &mut Value) -> io::Result<Value> {
    let samples = payload
        .get_mut("samples")
        .map(Value::take)
        .unwrap_or(Value::Array(Vec::new()));
    let empty = samples.as_array().is_none_or(|list| list.is_empty());
    if empty {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "recording payload has no samples (expected a non-empty `samples` array)",
        ));
    }
    Ok(samples)
}

/// Teto da gravacao que `record save` aceita de uma vez.
///
/// O payload e lido inteiro para uma String e depois vira `serde_json::Value`,
/// que custa varias vezes o tamanho do JSON. Sem teto, o span de 1440 minutos
/// que o widget oferece chega a ~1,3 GB de JSON e mata o processo pelo OOM.
/// Um erro com o tamanho e o limite e muito melhor que um kill sem mensagem.
const MAX_SAVE_PAYLOAD_BYTES: u64 = 256 * 1024 * 1024;

// qual:allow(test_quality, untested) reason: "so resolve a stdin real; o teto e a leitura sao exercitados em read_payload_capped"
fn read_payload_from_stdin() -> io::Result<String> {
    read_payload_capped(&mut io::stdin().lock())
}

/// O leitor injetado, que e o que os testes exercitam.
fn read_payload_capped(reader: &mut impl io::BufRead) -> io::Result<String> {
    let mut buf = String::new();
    let n = reader.read_line(&mut buf)?;
    if n == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "Empty input on stdin",
        ));
    }

    let trimmed = buf.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Ok(buf);
    }

    // O resto so vem quando a primeira linha nao fechou o objeto. Ler um byte
    // alem do teto e como se descobre que o teto foi passado.
    let budget = MAX_SAVE_PAYLOAD_BYTES.saturating_sub(buf.len() as u64);
    let read = reader.take(budget + 1).read_to_string(&mut buf)?;
    if read as u64 > budget {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "recording payload is larger than {MAX_SAVE_PAYLOAD_BYTES} bytes; \
                 record a shorter span or raise the limit"
            ),
        ));
    }
    Ok(buf)
}

// qual:allow(test_quality, untested) reason: "resolve o argumento e imprime o resultado de save_session_data_in, que e testado"
pub fn save_recording(arg: Option<&str>) -> io::Result<()> {
    let raw = match arg {
        Some(path_str) => {
            let p = if let Some(rest) = path_str.strip_prefix("~/") {
                get_home_dir().join(rest)
            } else {
                PathBuf::from(path_str)
            };
            if p.exists() {
                fs::read_to_string(&p)?
            } else {
                path_str.to_string()
            }
        }
        None => read_payload_from_stdin()?,
    };

    let mut payload: Value = serde_json::from_str(&raw)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("Invalid JSON: {}", e)))?;

    let samples = take_samples(&mut payload)?;
    let sample_count = samples.as_array().map(|a| a.len()).unwrap_or(0);
    let dur_secs = payload
        .get("duration_seconds")
        .and_then(|v| v.as_u64())
        .unwrap_or(sample_count as u64);
    let metric_focus = payload
        .get("metric_focus")
        .and_then(|v| v.as_str())
        .unwrap_or("ALL");

    let meta = save_session_data(samples, dur_secs, metric_focus)?;

    let resp = serde_json::json!({
        "status": "ok",
        "id": meta.id,
        "filename": meta.filename,
        "path": meta.path,
        "duration": meta.duration,
        "date": meta.date,
        "time": meta.time,
        "sample_count": meta.sample_count
    });

    let body = serde_json::to_string(&resp).map_err(io::Error::other)?;
    super::write_stdout_line(&body)
}

// qual:allow(test_quality, untested) reason: "prints a resolved file; resolve_recording_path is tested"
pub fn get_recording(target: Option<&str>) -> io::Result<()> {
    let target = target.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Missing recording ID or file path",
        )
    })?;
    let (rec_dir, _) = get_config();

    let path = recording_path_for(target, &rec_dir)?;

    if !path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Recording file not found: {:?}", path),
        ));
    }

    // Streamed: a gravacao ja esta no disco e so precisa sair pela stdout, e
    // uma copia inteira dela na memoria nao compra nada aqui.
    use std::io::Write;
    let mut file = io::BufReader::new(fs::File::open(&path)?);
    let mut out = io::stdout().lock();
    io::copy(&mut file, &mut out)?;
    out.write_all(b"\n")?;
    out.flush()
}

pub fn load_recording_payload(target: &str) -> io::Result<RecordingPayload> {
    let (rec_dir, _) = get_config();
    let path = recording_path_for(target, &rec_dir)?;

    if !path.exists() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("Recording file not found: {:?}", path),
        ));
    }

    // `from_reader` evita manter o arquivo inteiro numa String antes de
    // deserializar: numa gravacao de 108 MB isso era uma copia de 108 MB.
    let reader = io::BufReader::new(fs::File::open(&path)?);
    let payload: RecordingPayload = serde_json::from_reader(reader)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("Invalid JSON: {}", e)))?;
    Ok(payload)
}

pub fn delete_recording_by_id(target: &str) -> io::Result<bool> {
    let (rec_dir, _) = get_config();
    delete_recording_in(&rec_dir, target)
}

fn delete_recording_in(rec_dir: &Path, target: &str) -> io::Result<bool> {
    let path = recording_path_for(target, rec_dir)?;

    // Deleting is destructive and reachable from the CLI, so it stays inside
    // the recordings directory even when the caller passed an explicit path.
    if !is_inside(&path, rec_dir) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("Refusing to delete outside the recordings directory: {path:?}"),
        ));
    }

    if !path.exists() {
        return Ok(false);
    }

    // The recording itself decides the outcome: swallowing its error reported
    // "deleted" for a file that is still on disk, and the widget then showed a
    // list the user had just been told was shorter.
    fs::remove_file(&path)?;

    let mut p = path.clone();
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("rec")
        .to_string();
    // A sidecar is a cache of the recording that is already gone, so a failure
    // to remove one is not a failure to delete; it is swept with the temps.
    p.set_file_name(format!("{}.timeline.json", stem));
    let _ = fs::remove_file(&p);
    p.set_file_name(format!("{}.offsets.bin", stem));
    let _ = fs::remove_file(&p);
    Ok(true)
}

// qual:allow(test_quality, untested) reason: "prints the outcome of delete_recording_by_id, whose containment guard is tested"
pub fn delete_recording(target: Option<&str>) -> io::Result<()> {
    let target = target.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Missing recording ID or file path",
        )
    })?;

    let status = if delete_recording_by_id(target)? {
        serde_json::json!({"status": "ok", "deleted": target})
    } else {
        serde_json::json!({"status": "not_found", "target": target})
    };
    super::write_stdout_line(&status.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Um sidecar sem a gravacao dele e so espaco ocupado: ninguem o lia e
    /// ninguem o apagava.
    #[test]
    fn a_sidecar_without_its_recording_is_swept() {
        let dir = std::env::temp_dir().join("perfo-orphan-sidecars");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");

        fs::write(dir.join("rec-20261209-120000.json"), "{}").expect("seed recording");
        fs::write(dir.join("rec-20261209-120000.timeline.json"), "[]").expect("seed sidecar");
        // Orfaos: a gravacao deles nao existe.
        fs::write(dir.join("rec-20260101-000000.timeline.json"), "[]").expect("seed orphan");
        fs::write(dir.join("rec-20260101-000000.offsets.bin"), [0u8; 8]).expect("seed orphan");
        // Nao e sidecar de gravacao: nao pode ser tocado.
        fs::write(dir.join("notas.timeline.json"), "x").expect("seed stranger");

        prune_recordings(&dir, 10);

        assert!(dir.join("rec-20261209-120000.timeline.json").exists());
        assert!(!dir.join("rec-20260101-000000.timeline.json").exists());
        assert!(!dir.join("rec-20260101-000000.offsets.bin").exists());
        assert!(dir.join("notas.timeline.json").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    /// Um payload sem teto virava OOM silencioso: o span de 1440 minutos que o
    /// widget oferece chega a ~1,3 GB de JSON, lido para String e depois para
    /// Value. Erro com numero e muito melhor que kill sem mensagem.
    /// O teto so protege se ele de fato recusar. Antes de existir, `record
    /// save` lia o payload inteiro para String e depois para Value, e o span
    /// de 1440 min matava o processo pelo OOM sem mensagem nenhuma.
    ///
    /// Que o teto fique ABAIXO do maior span que o widget oferece e o que o
    /// torna util: a 1440 min, pelo tamanho por amostra que o repo mede
    /// (2 h ~ 108 MB, src/recordings/README.md), o payload passa de 1 GB,
    /// varias vezes os 256 MiB daqui. Desde o spool este caminho e o antigo:
    /// gravacao nova nem passa pelo `save`.
    #[test]
    fn the_payload_reader_refuses_more_than_the_cap_and_names_the_limit() {
        // Uma primeira linha que nao fecha o objeto forca o caminho do teto.
        let mut entrada = Vec::from("{\"samples\": [\n");
        entrada.resize(MAX_SAVE_PAYLOAD_BYTES as usize + 64, b'x');
        let erro = read_payload_capped(&mut &entrada[..])
            .expect_err("payload acima do teto deveria ser recusado");
        assert_eq!(erro.kind(), io::ErrorKind::InvalidData);
        assert!(
            erro.to_string()
                .contains(&MAX_SAVE_PAYLOAD_BYTES.to_string()),
            "a mensagem nao diz qual e o limite: {erro}"
        );

        // Um objeto que fecha na primeira linha volta sem ler mais nada: e o
        // caminho que o widget usa.
        let uma_linha = b"{\"samples\":[{\"cpu\":1}]}\n";
        let lido = read_payload_capped(&mut &uma_linha[..]).expect("uma linha");
        assert_eq!(lido.trim(), "{\"samples\":[{\"cpu\":1}]}");

        // Stdin vazia e erro com nome, nao uma gravacao de zero amostra.
        let erro = read_payload_capped(&mut &b""[..]).expect_err("stdin vazia");
        assert_eq!(erro.kind(), io::ErrorKind::UnexpectedEof);

        // Varias linhas abaixo do teto passam inteiras.
        let varias = b"{\n\"samples\":[{\"cpu\":1}]\n}\n";
        let lido = read_payload_capped(&mut &varias[..]).expect("varias linhas");
        assert!(
            lido.contains("cpu"),
            "o resto do payload nao foi lido: {lido:?}"
        );
    }

    /// A gravacao desempatada no mesmo segundo e a MAIS NOVA. Ordenar por nome
    /// cru a tratava como a mais velha, entao a rotacao apagava exatamente a
    /// que o usuario acabara de salvar.
    #[test]
    fn the_same_second_tiebreak_sorts_as_the_newer_recording() {
        assert_eq!(
            rotation_key("rec-20261209-120000.json"),
            ("rec-20261209-120000".to_string(), 0)
        );
        assert_eq!(
            rotation_key("rec-20261209-120000-1.json"),
            ("rec-20261209-120000".to_string(), 1)
        );
        assert!(
            rotation_key("rec-20261209-120000-1.json") > rotation_key("rec-20261209-120000.json"),
            "o desempate tem que ordenar como mais novo"
        );
        // Dois digitos nao podem ordenar como texto: -10 e mais novo que -9.
        assert!(
            rotation_key("rec-20261209-120000-10.json")
                > rotation_key("rec-20261209-120000-9.json")
        );
        // Um id normal termina em digitos e nao pode virar desempate de outro.
        assert_eq!(
            rotation_key("rec-20261209-115959.json"),
            ("rec-20261209-115959".to_string(), 0)
        );
        assert!(
            rotation_key("rec-20261209-120000.json") > rotation_key("rec-20261209-115959.json")
        );
    }

    /// A rotacao tem que podar a mais velha, nunca a recem-salva.
    #[test]
    fn rotation_keeps_the_newest_when_a_second_collides() {
        let dir = std::env::temp_dir().join("perfo-rotation-tiebreak");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");

        for name in [
            "rec-20261209-115959.json",
            "rec-20261209-120000.json",
            "rec-20261209-120000-1.json",
        ] {
            fs::write(dir.join(name), "{}").expect("seed recording");
        }

        prune_recordings(&dir, 1);

        assert!(
            dir.join("rec-20261209-120000-1.json").exists(),
            "a mais nova foi apagada"
        );
        assert!(!dir.join("rec-20261209-120000.json").exists());
        assert!(!dir.join("rec-20261209-115959.json").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    /// Reportar "apagado" para um arquivo que continua no disco fazia o widget
    /// mostrar de volta a gravacao que ele acabara de dizer que sumiu.
    #[test]
    fn a_delete_that_fails_is_not_reported_as_done() {
        let dir = std::env::temp_dir().join("perfo-delete-fails");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");

        // Um diretorio no lugar do arquivo faz `remove_file` falhar com EISDIR,
        // que e deterministico e vale tambem quando os testes rodam como root.
        let stuck = dir.join("rec-20260101-000000.json");
        fs::create_dir(&stuck).expect("create the stand-in");

        let err = delete_recording_in(&dir, "rec-20260101-000000")
            .expect_err("a removal that failed must not report success");
        assert!(stuck.exists(), "the stand-in should still be there");
        assert_ne!(err.kind(), io::ErrorKind::NotFound);

        // Ausente continua sendo "nao achei", nao erro.
        assert!(
            !delete_recording_in(&dir, "rec-20261231-235959").expect("absent is not an error"),
            "uma gravacao ausente nao e erro, mas tambem nao foi apagada"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_refuses_targets_outside_the_recordings_dir() {
        let dir = std::env::temp_dir().join("perfo-delete-guard-test");
        fs::create_dir_all(&dir).expect("create test dir");
        let victim = dir.join("victim.json");
        fs::write(&victim, "{}").expect("write victim");

        // PERFO_RECORDINGS_DIR points elsewhere, so an absolute path naming the
        // victim must be refused rather than deleted.
        let rec_dir = std::env::temp_dir().join("perfo-delete-guard-store");
        fs::create_dir_all(&rec_dir).expect("create store");
        unsafe {
            std::env::set_var("PERFO_RECORDINGS_DIR", &rec_dir);
        }

        let err = delete_recording_by_id(victim.to_str().expect("utf-8"))
            .expect_err("deleting outside the store must fail");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(victim.exists(), "the file must survive a refused delete");

        unsafe {
            std::env::remove_var("PERFO_RECORDINGS_DIR");
        }
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&rec_dir);
    }

    /// Rotation deletes user data, so the rule it applies is worth pinning:
    /// keep the `max_recs` newest `rec-*.json`, take each one's sidecars with
    /// it, and never touch a file that is not a recording.
    #[test]
    fn rotation_keeps_the_newest_recordings_and_their_sidecars() {
        let dir = std::env::temp_dir().join("perfo-prune-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test dir");

        // Names sort chronologically, which is what rotation orders by.
        for stamp in ["20260101-000000", "20260102-000000", "20260103-000000"] {
            fs::write(dir.join(format!("rec-{stamp}.json")), "{}").expect("write recording");
            fs::write(dir.join(format!("rec-{stamp}.timeline.json")), "{}")
                .expect("write timeline");
            fs::write(dir.join(format!("rec-{stamp}.offsets.bin")), []).expect("write offsets");
        }
        fs::write(dir.join("notes.txt"), "keep me").expect("write unrelated file");

        prune_recordings(&dir, 2);

        assert!(dir.join("rec-20260103-000000.json").exists());
        assert!(dir.join("rec-20260102-000000.json").exists());
        assert!(
            !dir.join("rec-20260101-000000.json").exists(),
            "the oldest recording must be rotated out"
        );
        // The sidecars of a rotated recording would otherwise leak forever.
        assert!(!dir.join("rec-20260101-000000.timeline.json").exists());
        assert!(!dir.join("rec-20260101-000000.offsets.bin").exists());
        // A survivor keeps everything it came with.
        assert!(dir.join("rec-20260103-000000.timeline.json").exists());
        assert!(dir.join("rec-20260103-000000.offsets.bin").exists());
        assert!(dir.join("notes.txt").exists(), "rotation is not a cleaner");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rotation_below_the_limit_deletes_nothing() {
        let dir = std::env::temp_dir().join("perfo-prune-noop-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test dir");
        fs::write(dir.join("rec-20260101-000000.json"), "{}").expect("write recording");

        prune_recordings(&dir, crate::recordings::paths::DEFAULT_MAX_RECORDINGS);

        assert!(dir.join("rec-20260101-000000.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    /// `record save` aceitava `{}` e criava uma gravacao de zero amostras que o
    /// menu do widget listava como qualquer outra, sem sinal de que estava vazia.
    #[test]
    fn take_samples_rejects_an_empty_payload() {
        let mut missing = serde_json::json!({});
        assert_eq!(
            take_samples(&mut missing)
                .expect_err("missing samples")
                .kind(),
            io::ErrorKind::InvalidData
        );

        let mut empty = serde_json::json!({"samples": []});
        assert_eq!(
            take_samples(&mut empty).expect_err("empty samples").kind(),
            io::ErrorKind::InvalidData
        );

        let mut not_a_list = serde_json::json!({"samples": 5});
        assert_eq!(
            take_samples(&mut not_a_list)
                .expect_err("samples must be an array")
                .kind(),
            io::ErrorKind::InvalidData
        );
    }

    /// O `.cloned()` duplicava a arvore inteira antes de gravar; o `.take()`
    /// move, entao o payload original tem que ficar sem as amostras.
    #[test]
    fn take_samples_moves_instead_of_cloning() {
        let mut payload = serde_json::json!({"samples": [{"cpu": 1}], "duration_seconds": 1});
        let samples = take_samples(&mut payload).expect("samples present");
        assert_eq!(samples.as_array().expect("array").len(), 1);
        assert!(payload["samples"].is_null(), "the payload must be emptied");
    }

    /// `write_atomic` nao consegue limpar depois de um SIGKILL: o temporario
    /// fica no diretorio com o tamanho da gravacao inteira. A varredura roda no
    /// prune, que ja acontece no save e no list.
    #[test]
    fn rotation_sweeps_an_orphaned_temp_file_but_keeps_a_fresh_one() {
        let dir = std::env::temp_dir().join("perfo-prune-temp-test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test dir");

        let stale = dir.join(".rec-old.json.123.0.tmp");
        let fresh = dir.join(".rec-new.json.124.0.tmp");
        fs::write(&stale, "half a recording").expect("write stale temp");
        fs::write(&fresh, "a write in progress").expect("write fresh temp");
        let two_hours_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(7200);
        crate::recordings::test_support::filetime_set(&stale, two_hours_ago);

        prune_recordings(&dir, crate::recordings::paths::DEFAULT_MAX_RECORDINGS);

        assert!(
            !stale.exists(),
            "an orphan from a killed write must be swept"
        );
        assert!(
            fresh.exists(),
            "a temp from a live write must be left alone"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// O id tem resolucao de 1 segundo. Duas gravacoes salvas dentro do mesmo
    /// segundo escreviam no mesmo arquivo, e a segunda apagava a primeira sem
    /// aviso (e o id respondido apontava para o arquivo errado no delete).
    #[test]
    fn a_save_in_the_same_second_does_not_overwrite_the_previous_one() {
        let dir = std::env::temp_dir().join("perfo-same-second-save");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create dir");

        let (_, _, base_id) = crate::recordings::format::local_datetime_strings();
        let occupied = dir.join(format!("{base_id}.json"));
        fs::write(&occupied, "a sessao que ja estava la").expect("seed the name");

        let meta = save_session_data_in(&dir, 10, serde_json::json!([{"cpu": 1}]), 1, "ALL")
            .expect("save the second session");

        assert_ne!(meta.id, base_id, "the second save reused the first id");
        assert_eq!(
            fs::read_to_string(&occupied).expect("read the seeded session"),
            "a sessao que ja estava la",
            "the first session must survive"
        );

        let written: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(&meta.filename)).expect("read the new session"),
        )
        .expect("the new session is json");
        assert_eq!(
            written["id"], meta.id,
            "the header id has to name the file it was written to, or delete hits the wrong one"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
