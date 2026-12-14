//! Установка `llama-server`: официальные сборки llama.cpp (ggml-org) скачиваются с GitHub
//! с проверкой SHA-256 и распаковываются в `<base>/llama-cuda` и `<base>/llama-cpu`.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::server::{Build, EXE_NAME, exe_path};
use crate::transcribe::models::{ModelError, download_file_resumable};

#[path = "archive.rs"]
mod archive;
use archive::extract_tar_gz;

/// Закреплённая версия llama.cpp. Размеры и SHA-256 — из API релиза на GitHub (поле `digest`).
pub const LLAMA_TAG: &str = "b11882";

/// Файл релиза.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub name: String,
    pub url: String,
    pub size: u64,
    pub sha256: String,
}

fn release(name: &str, size: u64, sha256: &str) -> Artifact {
    Artifact {
        name: name.to_string(),
        url: format!("https://github.com/ggml-org/llama.cpp/releases/download/{LLAMA_TAG}/{name}"),
        size,
        sha256: sha256.to_string(),
    }
}

/// Что скачать для сборки. CUDA-сборке нужны ещё библиотеки CUDA (`cudart`): без них она
/// не запустится на компьютере, где не установлен CUDA Toolkit.
pub fn artifacts(build: Build) -> Vec<Artifact> {
    if cfg!(target_os = "macos") {
        return vec![macos_artifact(cfg!(target_arch = "aarch64"))];
    }
    match build {
        Build::Cpu => vec![release(
            "llama-b11882-bin-win-cpu-x64.zip",
            24_216_877,
            "75f64ada2404d4b011a81f13871bd9a4bede78bfcc594b9b2a2dca1f462574b1",
        )],
        // Библиотеки CUDA (cudart-архив) скачиваются отдельно в `<данные>/cuda`: они нужны и
        // llama-server, и whisper, поэтому качать их дважды незачем.
        Build::Cuda => vec![release(
            "llama-b11882-bin-win-cuda-13.4-x64.zip",
            164_707_728,
            "7773dc3c6b73581a8b4945bb78d2ce00f858bd1f66c9287f9fcd11be50e64633",
        )],
    }
}

/// Официальные tar.gz: размеры и digest сверены с API и скачанными файлами.
fn macos_artifact(arm64: bool) -> Artifact {
    if arm64 {
        release("llama-b11882-bin-macos-arm64.tar.gz", 16_287_962,
            "b9cdda9bc06af0206af83837e6094c260a3d5ac475e4c9aa44e349cffceb9641")
    } else {
        release("llama-b11882-bin-macos-x64.tar.gz", 12_022_765,
            "813088df1e4a26378832a61d5ba8d70ee29e7272851d305fc87fcd54e25212b3")
    }
}

/// Библиотеки CUDA 13.4 (cudart, cuBLAS, cuBLASLt) из того же релиза llama.cpp.
pub fn cuda_runtime_artifact() -> Artifact {
    release(
        "cudart-llama-bin-win-cuda-13.4-x64.zip",
        423_535_356,
        "738f8c251ac22b70c3ae6f83a10cf222725df0395246a2cf58f32bdb85fbe668",
    )
}

/// Файл, по которому видно, что библиотеки CUDA распакованы целиком.
const CUDA_PROBE: &str = "cublasLt64_13.dll";

/// Библиотеки CUDA на месте той версии, что закреплена в `LLAMA_TAG`.
pub fn cuda_runtime_installed(dir: &Path) -> bool {
    dir.join(CUDA_PROBE).is_file() && fs::read_to_string(dir.join(MARKER)).is_ok_and(|t| t.trim() == LLAMA_TAG)
}

/// Скачивает и распаковывает библиотеки CUDA в `dir`. Архив лежит в `<base>/downloads`.
pub fn install_cuda_runtime(
    base: &Path,
    dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), InstallError> {
    install_cuda_runtime_from(base, dir, &cuda_runtime_artifact(), cancel, progress)
}

pub fn install_cuda_runtime_from(
    base: &Path,
    dir: &Path,
    artifact: &Artifact,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), InstallError> {
    if cuda_runtime_installed(dir) {
        return Ok(());
    }
    let downloads = base.join("downloads");
    fs::create_dir_all(&downloads)?;
    let zip_path = downloads.join(&artifact.name);
    download_file_resumable(&artifact.url, &zip_path, artifact.size, &artifact.sha256, cancel, progress)?;
    let staging = dir.with_extension("new");
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;
    let result = (|| {
        extract_zip(&zip_path, &staging)?;
        if !staging.join(CUDA_PROBE).is_file() {
            return Err(InstallError::BadArchive(format!("нет {CUDA_PROBE}")));
        }
        fs::write(staging.join(MARKER), LLAMA_TAG)?;
        let _ = fs::remove_dir_all(dir);
        fs::rename(&staging, dir)?;
        let _ = fs::remove_file(&zip_path);
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

const MARKER: &str = ".installed";

fn build_dir(base: &Path, build: Build) -> PathBuf {
    base.join(build.dir_name())
}

/// Сборка установлена той версии, что закреплена в `LLAMA_TAG`.
pub fn is_installed(base: &Path, build: Build) -> bool {
    exe_path(base, build).is_file()
        && fs::read_to_string(build_dir(base, build).join(MARKER)).is_ok_and(|t| t.trim() == LLAMA_TAG)
}

/// Скачивает и устанавливает сборку. `progress(файл, скачано, всего)`.
pub fn install(
    base: &Path,
    build: Build,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, u64, u64),
) -> Result<PathBuf, InstallError> {
    install_from(base, build, &artifacts(build), cancel, progress)
}

/// То же с произвольным списком файлов (в тестах — с локального сервера).
pub fn install_from(
    base: &Path,
    build: Build,
    artifacts: &[Artifact],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, u64, u64),
) -> Result<PathBuf, InstallError> {
    if is_installed(base, build) {
        return Ok(exe_path(base, build));
    }
    let downloads = base.join("downloads");
    fs::create_dir_all(&downloads)?;
    let dir = build_dir(base, build);
    let staging = base.join(format!("{}.new", build.dir_name()));
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging)?;

    let result = (|| {
        let mut zips = Vec::new();
        for a in artifacts {
            let zip_path = downloads.join(&a.name);
            download_file_resumable(&a.url, &zip_path, a.size, &a.sha256, cancel, &mut |d, t| {
                progress(&a.name, d, t)
            })?;
            zips.push(zip_path);
        }
        for z in &zips {
            if z.to_string_lossy().ends_with(".tar.gz") {
                extract_tar_gz(z, &staging)?;
            } else {
                extract_zip(z, &staging)?;
            }
        }
        if !staging.join(exe_name()).is_file() {
            return Err(InstallError::NoExecutable);
        }
        fs::write(staging.join(MARKER), LLAMA_TAG)?;
        // Заменяем целиком, чтобы старая версия не оставила лишних файлов.
        let _ = fs::remove_dir_all(&dir);
        fs::rename(&staging, &dir)?;
        for z in zips {
            let _ = fs::remove_file(z);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result.map(|()| exe_path(base, build))
}

fn exe_name() -> &'static str {
    EXE_NAME
}

/// Распаковывает архив в `dest`. Записи, выходящие за пределы `dest`, отклоняются.
pub fn extract_zip(zip_path: &Path, dest: &Path) -> Result<(), InstallError> {
    let mut archive = zip::ZipArchive::new(File::open(zip_path)?)
        .map_err(|e| InstallError::BadArchive(e.to_string()))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| InstallError::BadArchive(e.to_string()))?;
        let Some(rel) = entry.enclosed_name() else {
            return Err(InstallError::UnsafePath(String::from_utf8_lossy(entry.name_raw()).into_owned()));
        };
        let out = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out)?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        io::copy(&mut entry, &mut File::create(&out)?)?;
    }
    Ok(())
}

#[derive(Debug)]
pub enum InstallError {
    Download(ModelError),
    Io(io::Error),
    BadArchive(String),
    /// В архиве путь, выходящий за пределы каталога установки.
    UnsafePath(String),
    /// После распаковки нет `llama-server`.
    NoExecutable,
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Download(e) => write!(f, "{e}"),
            Self::Io(e) => write!(f, "ошибка диска: {e}"),
            Self::BadArchive(e) => write!(f, "архив llama.cpp повреждён: {e}"),
            Self::UnsafePath(p) => write!(f, "в архиве недопустимый путь: {p}"),
            Self::NoExecutable => write!(f, "в архиве нет llama-server"),
        }
    }
}

impl std::error::Error for InstallError {}

impl From<ModelError> for InstallError {
    fn from(e: ModelError) -> Self {
        Self::Download(e)
    }
}

impl From<io::Error> for InstallError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rust-app-install-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn zip_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = io::Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, data) in files {
                w.start_file(*name, opts).unwrap();
                w.write_all(data).unwrap();
            }
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    fn serve(body: Vec<u8>, times: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a.zip", listener.local_addr().unwrap());
        thread::spawn(move || {
            for _ in 0..times {
                let (mut s, _) = listener.accept().unwrap();
                let mut req = [0u8; 2048];
                let _ = s.read(&mut req);
                let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        url
    }

    fn artifact(url: String, body: &[u8], name: &str) -> Artifact {
        Artifact {
            name: name.into(),
            url,
            size: body.len() as u64,
            sha256: Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect(),
        }
    }

    #[test]
    fn release_table_points_to_official_github_and_has_valid_sums() {
        for build in [Build::Cpu, Build::Cuda] {
            for a in artifacts(build) {
                assert!(a.url.starts_with("https://github.com/ggml-org/llama.cpp/releases/download/b"));
                assert!(a.url.ends_with(&a.name));
                assert!(a.name.ends_with(if cfg!(target_os = "macos") { ".tar.gz" } else { ".zip" }));
                assert_eq!(a.sha256.len(), 64);
                assert!(a.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            }
        }
        // CUDA-сборке нужны библиотеки CUDA отдельным архивом.
        assert_eq!(artifacts(Build::Cuda).len(), 1);
        assert_eq!(artifacts(Build::Cpu).len(), 1);
        let cudart = cuda_runtime_artifact();
        assert!(cudart.name.starts_with("cudart") && cudart.sha256.len() == 64);
        assert!(cudart.url.starts_with("https://github.com/ggml-org/llama.cpp/releases/download/"));
    }

    #[test]
    fn cuda_runtime_is_downloaded_extracted_and_marked() {
        let base = tmp_dir("cuda");
        let dir = base.join("cuda");
        let zip = zip_bytes(&[("cublasLt64_13.dll", b"LT"), ("cublas64_13.dll", b"BLAS")]);
        let art = artifact(serve(zip.clone(), 1), &zip, "cudart.zip");
        assert!(!cuda_runtime_installed(&dir));
        install_cuda_runtime_from(&base, &dir, &art, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert!(cuda_runtime_installed(&dir));
        assert_eq!(fs::read(dir.join("cublas64_13.dll")).unwrap(), b"BLAS");
        assert!(!base.join("downloads").join("cudart.zip").exists());
        assert!(!base.join("cuda.new").exists());
        // Повторная установка ничего не качает (сервер уже закрыт).
        install_cuda_runtime_from(&base, &dir, &art, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
    }

    #[test]
    fn cuda_archive_without_probe_file_is_rejected() {
        let base = tmp_dir("cuda-bad");
        let dir = base.join("cuda");
        let zip = zip_bytes(&[("other.dll", b"X")]);
        let art = artifact(serve(zip.clone(), 1), &zip, "cudart.zip");
        let r = install_cuda_runtime_from(&base, &dir, &art, &AtomicBool::new(false), &mut |_, _| {});
        assert!(matches!(r, Err(InstallError::BadArchive(_))));
        assert!(!dir.exists() && !base.join("cuda.new").exists());
    }

    #[test]
    fn installs_downloads_extracts_marks_and_cleans_up() {
        let base = tmp_dir("ok");
        let main = zip_bytes(&[(exe_name(), b"EXE"), ("ggml.dll", b"DLL")]);
        let extra = zip_bytes(&[("cudart64_13.dll", b"CUDART")]);
        let arts = [
            artifact(serve(main.clone(), 1), &main, "main.zip"),
            artifact(serve(extra.clone(), 1), &extra, "extra.zip"),
        ];
        assert!(!is_installed(&base, Build::Cuda));
        let mut seen = Vec::new();
        let exe = install_from(&base, Build::Cuda, &arts, &AtomicBool::new(false), &mut |n, _, _| {
            if seen.last().map(String::as_str) != Some(n) {
                seen.push(n.to_string());
            }
        })
        .unwrap();
        assert_eq!(exe, exe_path(&base, Build::Cuda));
        assert_eq!(fs::read(&exe).unwrap(), b"EXE");
        let dir = build_dir(&base, Build::Cuda);
        assert_eq!(fs::read(dir.join("cudart64_13.dll")).unwrap(), b"CUDART");
        assert!(is_installed(&base, Build::Cuda));
        assert_eq!(is_installed(&base, Build::Cpu), cfg!(target_os = "macos") && cfg!(target_arch = "aarch64"));
        assert_eq!(seen, vec!["main.zip", "extra.zip"]);
        assert!(!base.join("downloads").join("main.zip").exists());
        assert!(!base.join("llama-cuda.new").exists());
        // Повторная установка ничего не качает (серверы уже закрыты).
        install_from(&base, Build::Cuda, &arts, &AtomicBool::new(false), &mut |_, _, _| {}).unwrap();
    }

    #[test]
    fn wrong_checksum_installs_nothing() {
        let base = tmp_dir("sum");
        let main = zip_bytes(&[(exe_name(), b"EXE")]);
        let mut art = artifact(serve(main.clone(), 1), &main, "main.zip");
        art.sha256 = "0".repeat(64);
        let r = install_from(&base, Build::Cpu, &[art], &AtomicBool::new(false), &mut |_, _, _| {});
        assert!(matches!(r, Err(InstallError::Download(ModelError::ChecksumMismatch))));
        assert!(!is_installed(&base, Build::Cpu));
        assert!(!build_dir(&base, Build::Cpu).exists() && !base.join("llama-cpu.new").exists());
    }

    #[test]
    fn archive_without_server_or_with_escaping_path_is_rejected() {
        let base = tmp_dir("bad");
        let no_exe = zip_bytes(&[("readme.txt", b"x")]);
        let r = install_from(&base, Build::Cpu, &[artifact(serve(no_exe.clone(), 1), &no_exe, "a.zip")], &AtomicBool::new(false), &mut |_, _, _| {});
        assert!(matches!(r, Err(InstallError::NoExecutable)));
        assert!(!build_dir(&base, Build::Cpu).exists());

        let evil = zip_bytes(&[("../evil.txt", b"x"), (exe_name(), b"EXE")]);
        let r = install_from(&base, Build::Cpu, &[artifact(serve(evil.clone(), 1), &evil, "e.zip")], &AtomicBool::new(false), &mut |_, _, _| {});
        assert!(matches!(r, Err(InstallError::UnsafePath(_))), "{r:?}");
        assert!(!base.join("evil.txt").exists() && !base.parent().unwrap().join("evil.txt").exists());
    }

    #[test]
    fn old_version_marker_means_not_installed() {
        let base = tmp_dir("old");
        let dir = build_dir(&base, Build::Cpu);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(exe_name()), b"EXE").unwrap();
        fs::write(dir.join(MARKER), "b1").unwrap();
        assert!(!is_installed(&base, Build::Cpu));
        fs::write(dir.join(MARKER), LLAMA_TAG).unwrap();
        assert!(is_installed(&base, Build::Cpu));
    }

    /// Реальная установка CPU-сборки (24 МБ) с GitHub. Нужна сеть.
    /// Запуск: `cargo test real_llama_install -- --ignored`. С `LLAMA_INSTALL_DIR` ставит
    /// в этот каталог, а `LLAMA_INSTALL_CUDA=1` берёт сборку CUDA (около 590 МБ).
    #[test]
    #[ignore]
    fn real_llama_install() {
        let base = std::env::var_os("LLAMA_INSTALL_DIR").map_or_else(|| tmp_dir("real"), PathBuf::from);
        let build = if std::env::var_os("LLAMA_INSTALL_CUDA").is_some() { Build::Cuda } else { Build::Cpu };
        let exe = install(&base, build, &AtomicBool::new(false), &mut |name, done, total| {
            println!("{name}: {done}/{total}");
        })
        .unwrap();
        assert!(exe.is_file() && is_installed(&base, build));
        let output = std::process::Command::new(&exe)
            .arg("--version").current_dir(exe.parent().unwrap()).output().unwrap();
        assert!(output.status.success(), "llama-server --version: {}", String::from_utf8_lossy(&output.stderr));
    }
}
