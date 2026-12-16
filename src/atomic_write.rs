//! Substituicao atomica de um arquivo que outro processo pode estar lendo.
//!
//! Gravacoes e os dois sidecars sao lidos enquanto o escritor roda: o widget
//! le o `.timeline.json` com um FileView bloqueante e `record inspect` le o
//! `.offsets.bin`. Escrever no lugar deixa o leitor ver metade do arquivo e, se
//! o escritor morre no meio, deixa um arquivo truncado que passa a parecer
//! valido para sempre, porque o portao de frescor e so mtime.
//!
//! Escreve um irmao temporario e renomeia por cima: o rename e atomico dentro
//! do mesmo sistema de arquivos, entao o leitor ve o conteudo antigo ou o novo.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Numero do temporario. Sem ele, dois escritores no mesmo processo colidiriam.
static TEMP_SERIAL: AtomicU64 = AtomicU64::new(0);

fn temp_path(path: &Path) -> io::Result<PathBuf> {
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("path has no parent directory: {path:?}"),
            )
        })?;
    let name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path has no file name: {path:?}"),
        )
    })?;

    let serial = TEMP_SERIAL.fetch_add(1, Ordering::Relaxed);
    let mut temp = std::ffi::OsString::from(".");
    temp.push(name);
    temp.push(format!(".{}.{serial}.tmp", std::process::id()));
    Ok(parent.join(temp))
}

/// Escreve `bytes` em `path` via temporario + rename.
///
/// Os dados vao ao disco antes do rename, e o diretorio e sincronizado depois.
/// Sem isso o rename pode sobreviver a uma queda de energia e os dados nao, e
/// o resultado e um arquivo vazio que o portao de frescor (so mtime) aceita.
pub(crate) fn write_atomic(path: &Path, bytes: impl AsRef<[u8]>) -> io::Result<()> {
    write_atomic_with(path, |file| {
        use std::io::Write;
        file.write_all(bytes.as_ref())
    })
}

/// A mesma troca atomica, para conteudo que nao cabe na memoria.
///
/// `fill` recebe o arquivo temporario e escreve nele em fluxo. Uma gravacao de
/// 24 h sao ~1,4 GB: materializar isso numa String para chamar `write_atomic`
/// e justamente o que este caminho existe para evitar.
pub(crate) fn write_atomic_with(
    path: &Path,
    fill: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    let temp = temp_path(path)?;
    let result = durable_write_with(&temp, fill).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        // A failed write or rename must not leave a stray sibling behind.
        let _ = fs::remove_file(&temp);
        return result;
    }
    sync_parent_dir(path)
}

/// Modo 0600 porque o que passa por aqui sao gravacoes e relatorios, e eles
/// carregam a linha de comando completa de cada processo. Um token passado como
/// argumento acabava num arquivo legivel por qualquer conta da maquina.
/// Criado ja com o modo certo, para nao existir uma janela em 0644.
const PRIVATE_MODE: u32 = 0o600;

fn durable_write_with(
    temp: &Path,
    fill: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;

    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_MODE)
        .open(temp)?;
    fill(&mut file)?;
    file.sync_all()
}

/// Um rename so e duravel depois que o diretorio que o contem e sincronizado.
fn sync_parent_dir(path: &Path) -> io::Result<()> {
    let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) else {
        return Ok(());
    };
    fs::File::open(dir)?.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("perfo-atomic-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    fn leftovers(dir: &Path) -> Vec<PathBuf> {
        fs::read_dir(dir)
            .expect("read scratch dir")
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "tmp"))
            .collect()
    }

    #[test]
    fn the_target_holds_the_new_bytes_and_no_temp_survives() {
        let dir = scratch("replace");
        let target = dir.join("rec.json");
        fs::write(&target, "old").expect("seed old content");

        write_atomic(&target, "new content").expect("write");

        assert_eq!(
            fs::read_to_string(&target).expect("read back"),
            "new content"
        );
        assert!(leftovers(&dir).is_empty(), "a temp file was left behind");
        let _ = fs::remove_dir_all(&dir);
    }

    /// Gravacoes e relatorios carregam a linha de comando de cada processo, e
    /// um token passado como argumento nao pode ficar legivel para a maquina
    /// inteira.
    #[test]
    fn what_is_written_is_private_to_the_user() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch("mode");
        let target = dir.join("rec.json");
        write_atomic(&target, "secret").expect("write");

        let mode = fs::metadata(&target).expect("stat").permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "mode was {:04o}", mode & 0o777);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_parent_directory_fails_without_leaving_anything() {
        let dir = scratch("missing-parent");
        let target = dir.join("nope").join("rec.json");

        let err = write_atomic(&target, "x").expect_err("parent does not exist");

        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert!(!dir.join("nope").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_path_without_a_parent_is_rejected() {
        let err = write_atomic(Path::new(""), "x").expect_err("empty path has no parent");
        assert_eq!(err.kind(), io::ErrorKind::InvalidInput);
    }
}
