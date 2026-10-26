//! Модели whisper (ggml): список, скачивание с прогрессом и проверка SHA-256.
//!
//! Скачивание блокирующее: вызывать из рабочего потока (`spawn_blocking`), не из async-кода.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

/// Описание модели. Размер и SHA-256 получены HEAD-запросом к Hugging Face
/// (заголовки `X-Linked-Size` и `X-Linked-ETag`) 2026-10-26; для tiny ETag совпал
/// с SHA-256 файла, так что для остальных моделей ETag считается суммой содержимого.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModelSpec {
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// Модели, доступные в приложении. `tiny` нужна только для тестов и отладки.
pub const MODELS: &[ModelSpec] = &[
    ModelSpec {
        name: "tiny",
        size: 77_691_713,
        sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
    },
    ModelSpec {
        name: "small",
        size: 487_601_967,
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
    },
    ModelSpec {
        name: "medium",
        size: 1_533_763_059,
        sha256: "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208",
    },
    ModelSpec {
        name: "large-v3",
        size: 3_095_033_483,
        sha256: "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
    },
];

const BASE_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main";

impl ModelSpec {
    pub fn find(name: &str) -> Option<&'static ModelSpec> {
        MODELS.iter().find(|m| m.name == name)
    }

    pub fn file_name(&self) -> String {
        format!("ggml-{}.bin", self.name)
    }

    pub fn url(&self) -> String {
        format!("{BASE_URL}/{}", self.file_name())
    }

    pub fn path_in(&self, models_dir: &Path) -> PathBuf {
        models_dir.join(self.file_name())
    }

    /// Файл на месте и нужного размера. Сумма не считается: на гигабайтах это секунды;
    /// файл попадает под этим именем только после успешной проверки суммы при скачивании.
    pub fn is_installed(&self, models_dir: &Path) -> bool {
        fs::metadata(self.path_in(models_dir)).map(|m| m.len() == self.size).unwrap_or(false)
    }
}

#[derive(Debug)]
pub enum ModelError {
    UnknownModel(String),
    Network(String),
    /// Сервер ответил не 200.
    Http(u16),
    Io(io::Error),
    /// Скачано не столько, сколько ожидалось.
    SizeMismatch { expected: u64, actual: u64 },
    ChecksumMismatch,
    Cancelled,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownModel(n) => write!(f, "неизвестная модель: {n}"),
            Self::Network(e) => write!(f, "ошибка сети: {e}"),
            Self::Http(c) => write!(f, "сервер моделей ответил кодом {c}"),
            Self::Io(e) => write!(f, "ошибка диска: {e}"),
            Self::SizeMismatch { expected, actual } => {
                write!(f, "скачано {actual} байт вместо {expected}")
            }
            Self::ChecksumMismatch => write!(f, "контрольная сумма модели не совпала"),
            Self::Cancelled => write!(f, "загрузка отменена"),
        }
    }
}

impl std::error::Error for ModelError {}

impl From<io::Error> for ModelError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Скачивает модель в `models_dir` и возвращает путь к ней.
/// `progress(скачано, всего)` вызывается не чаще раза в 200 мс и в конце.
pub fn download_model(
    name: &str,
    models_dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<PathBuf, ModelError> {
    let spec = ModelSpec::find(name).ok_or_else(|| ModelError::UnknownModel(name.to_string()))?;
    fs::create_dir_all(models_dir)?;
    let dest = spec.path_in(models_dir);
    download_file(&spec.url(), &dest, spec.size, spec.sha256, cancel, progress)?;
    Ok(dest)
}

/// Скачивает `url` в `dest` через `<dest>.tmp`, проверяет размер и SHA-256, затем переименовывает.
/// При любой ошибке и при отмене временный файл удаляется.
pub fn download_file(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ModelError> {
    download_file_with(url, dest, expected_size, expected_sha256, cancel, progress, false)
}

/// То же, но с докачкой для больших файлов (языковые модели, сборки llama.cpp).
/// Недокачанный `<dest>.tmp` после сетевой ошибки, ошибки диска или отмены остаётся, и
/// следующий вызов продолжает с места обрыва (запрос `Range`; если сервер его не поддерживает,
/// скачивание начинается заново). При несовпадении размера или суммы файл удаляется.
pub fn download_file_resumable(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ModelError> {
    download_file_with(url, dest, expected_size, expected_sha256, cancel, progress, true)
}

fn download_file_with(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    resume: bool,
) -> Result<(), ModelError> {
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);

    let result = fetch_to(url, &tmp, expected_size, expected_sha256, cancel, progress, resume);
    if let Err(e) = &result {
        let broken = matches!(e, ModelError::SizeMismatch { .. } | ModelError::ChecksumMismatch);
        if !resume || broken {
            let _ = fs::remove_file(&tmp);
        }
        return result;
    }
    fs::rename(&tmp, dest)?;
    Ok(())
}

fn fetch_to(
    url: &str,
    tmp: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    resume: bool,
) -> Result<(), ModelError> {
    let mut hasher = Sha256::new();
    let mut done: u64 = 0;

    // Продолжение: считаем сумму уже скачанной части.
    let existing = if resume { fs::metadata(tmp).map(|m| m.len()).unwrap_or(0) } else { 0 };
    let mut resumed_from = 0;
    if existing > 0 && existing < expected_size {
        let mut f = File::open(tmp)?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
        }
        resumed_from = existing;
    } else if existing > 0 {
        // Файл не меньше ожидаемого размера: он испорчен, начинаем заново.
        fs::remove_file(tmp)?;
    }

    // У blocking-клиента по умолчанию общий тайм-аут 30 с, для гигабайтов он не подходит.
    let client = reqwest::blocking::Client::builder()
        .connect_timeout(Duration::from_secs(30))
        .timeout(None::<Duration>)
        .build()
        .map_err(|e| ModelError::Network(e.to_string()))?;
    let mut req = client.get(url);
    if resumed_from > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={resumed_from}-"));
    }
    let mut resp = req.send().map_err(|e| ModelError::Network(e.to_string()))?;
    let status = resp.status().as_u16();
    let mut file = match (resumed_from, status) {
        (r, 206) if r > 0 => {
            done = r;
            fs::OpenOptions::new().append(true).open(tmp)?
        }
        // Сервер не поддержал докачку и отдаёт файл целиком, либо докачки не было.
        (_, 200) => {
            hasher = Sha256::new();
            File::create(tmp)?
        }
        (_, s) => return Err(ModelError::Http(s)),
    };

    let mut buf = vec![0u8; 256 * 1024];
    let mut last_report = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ModelError::Cancelled);
        }
        let n = resp.read(&mut buf).map_err(|e| ModelError::Network(e.to_string()))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        hasher.update(&buf[..n]);
        done += n as u64;
        if last_report.elapsed() >= Duration::from_millis(200) {
            progress(done, expected_size);
            last_report = Instant::now();
        }
    }
    file.flush()?;
    drop(file);
    progress(done, expected_size);

    if done != expected_size {
        // Обрыв посреди файла (сервер закрыл соединение раньше времени) при докачке — это
        // сетевая ошибка, а не повреждённый файл: остаток можно докачать.
        if resume && done < expected_size {
            return Err(ModelError::Network(format!("соединение оборвалось на {done} из {expected_size} байт")));
        }
        return Err(ModelError::SizeMismatch { expected: expected_size, actual: done });
    }
    if hex(&hasher.finalize()) != expected_sha256.to_ascii_lowercase() {
        return Err(ModelError::ChecksumMismatch);
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rust-app-models-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Локальный HTTP-сервер на один запрос: отдаёт `status` и `body`.
    fn serve_once(status: &'static str, body: Vec<u8>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/m.bin", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 2048];
            let _ = s.read(&mut req);
            let head =
                format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(&body);
        });
        url
    }

    fn sha(data: &[u8]) -> String {
        hex(&Sha256::digest(data))
    }

    #[test]
    fn table_is_sane() {
        for m in MODELS {
            assert_eq!(m.sha256.len(), 64, "{}", m.name);
            assert!(m.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(m.url().ends_with(&format!("/ggml-{}.bin", m.name)));
        }
        assert!(ModelSpec::find("small").is_some());
        assert!(ModelSpec::find("nope").is_none());
        assert!(matches!(
            download_model("nope", Path::new("."), &AtomicBool::new(false), &mut |_, _| {}),
            Err(ModelError::UnknownModel(_))
        ));
    }

    #[test]
    fn downloads_verifies_and_renames() {
        let dir = tmp_dir("ok");
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 253) as u8).collect();
        let url = serve_once("200 OK", body.clone());
        let dest = dir.join("ggml-x.bin");
        let mut last = (0, 0);
        download_file(
            &url,
            &dest,
            body.len() as u64,
            &sha(&body),
            &AtomicBool::new(false),
            &mut |d, t| last = (d, t),
        )
        .unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        assert_eq!(last, (body.len() as u64, body.len() as u64));
        assert!(!dir.join("ggml-x.bin.tmp").exists());
    }

    #[test]
    fn wrong_checksum_leaves_nothing() {
        let dir = tmp_dir("sum");
        let body = vec![7u8; 1000];
        let url = serve_once("200 OK", body.clone());
        let dest = dir.join("m.bin");
        let r = download_file(&url, &dest, 1000, &sha(b"other"), &AtomicBool::new(false), &mut |_, _| {});
        assert!(matches!(r, Err(ModelError::ChecksumMismatch)));
        assert!(!dest.exists() && !dir.join("m.bin.tmp").exists());
    }

    #[test]
    fn wrong_size_is_rejected() {
        let dir = tmp_dir("size");
        let body = vec![7u8; 1000];
        let url = serve_once("200 OK", body.clone());
        let dest = dir.join("m.bin");
        let r = download_file(&url, &dest, 2000, &sha(&body), &AtomicBool::new(false), &mut |_, _| {});
        assert!(matches!(r, Err(ModelError::SizeMismatch { expected: 2000, actual: 1000 })));
        assert!(!dest.exists() && !dir.join("m.bin.tmp").exists());
    }

    #[test]
    fn http_error_status_is_reported() {
        let dir = tmp_dir("http");
        let url = serve_once("404 Not Found", b"no".to_vec());
        let dest = dir.join("m.bin");
        let r = download_file(&url, &dest, 2, &sha(b"no"), &AtomicBool::new(false), &mut |_, _| {});
        assert!(matches!(r, Err(ModelError::Http(404))));
        assert!(!dest.exists());
    }

    #[test]
    fn cancel_stops_and_cleans_up() {
        let dir = tmp_dir("cancel");
        let body = vec![1u8; 100_000];
        let url = serve_once("200 OK", body.clone());
        let dest = dir.join("m.bin");
        let r = download_file(&url, &dest, 100_000, &sha(&body), &AtomicBool::new(true), &mut |_, _| {});
        assert!(matches!(r, Err(ModelError::Cancelled)));
        assert!(!dest.exists() && !dir.join("m.bin.tmp").exists());
    }

    /// Сервер с поддержкой `Range` (если `ranges`) на несколько запросов подряд.
    /// Возвращает адрес и список полученных значений заголовка Range.
    fn serve_ranges(
        body: Vec<u8>,
        ranges: bool,
        requests: usize,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/big.bin", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen2 = std::sync::Arc::clone(&seen);
        thread::spawn(move || {
            for _ in 0..requests {
                let (mut s, _) = listener.accept().unwrap();
                let mut req = vec![0u8; 4096];
                let n = s.read(&mut req).unwrap();
                let text = String::from_utf8_lossy(&req[..n]).to_string();
                let range = text
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                    .map(|l| l.split_once(':').unwrap().1.trim().to_string());
                seen2.lock().unwrap().push(range.clone());
                let start = match (&range, ranges) {
                    (Some(r), true) => r.trim_start_matches("bytes=").trim_end_matches('-').parse().unwrap(),
                    _ => 0usize,
                };
                let (status, extra) = if start > 0 {
                    ("206 Partial Content", format!("Content-Range: bytes {start}-{}/{}\r\n", body.len() - 1, body.len()))
                } else {
                    ("200 OK", String::new())
                };
                let part = &body[start..];
                let _ = write!(s, "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", part.len());
                let _ = s.write_all(part);
            }
        });
        (url, seen)
    }

    #[test]
    fn resumable_download_continues_from_leftover_tmp() {
        let dir = tmp_dir("resume");
        let body: Vec<u8> = (0..400_000u32).map(|i| (i % 247) as u8).collect();
        let dest = dir.join("big.bin");
        // Остаток прошлой попытки: первые 150 000 байт.
        fs::write(dir.join("big.bin.tmp"), &body[..150_000]).unwrap();
        let (url, seen) = serve_ranges(body.clone(), true, 1);
        let mut last = (0, 0);
        download_file_resumable(&url, &dest, body.len() as u64, &sha(&body), &AtomicBool::new(false), &mut |d, t| last = (d, t)).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        assert_eq!(seen.lock().unwrap()[0].as_deref(), Some("bytes=150000-"));
        assert_eq!(last, (400_000, 400_000));
        assert!(!dir.join("big.bin.tmp").exists());
    }

    #[test]
    fn resumable_download_restarts_when_server_ignores_range() {
        let dir = tmp_dir("norange");
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 241) as u8).collect();
        fs::write(dir.join("big.bin.tmp"), &body[..50_000]).unwrap();
        let (url, _) = serve_ranges(body.clone(), false, 1);
        let dest = dir.join("big.bin");
        download_file_resumable(&url, &dest, body.len() as u64, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
    }

    #[test]
    fn resumable_keeps_tmp_on_cancel_but_removes_it_when_sum_is_wrong() {
        let dir = tmp_dir("keep");
        let body = vec![5u8; 100_000];
        let (url, _) = serve_ranges(body.clone(), true, 2);
        let dest = dir.join("big.bin");
        let r = download_file_resumable(&url, &dest, 100_000, &sha(&body), &AtomicBool::new(true), &mut |_, _| {});
        assert!(matches!(r, Err(ModelError::Cancelled)));
        assert!(dir.join("big.bin.tmp").exists(), "после отмены остаток нужен для докачки");
        // Неверная сумма: файл испорчен и удаляется.
        let r = download_file_resumable(&url, &dest, 100_000, &sha(b"other"), &AtomicBool::new(false), &mut |_, _| {});
        assert!(matches!(r, Err(ModelError::ChecksumMismatch)));
        assert!(!dest.exists() && !dir.join("big.bin.tmp").exists());
    }

    #[test]
    fn oversized_leftover_is_discarded() {
        let dir = tmp_dir("over");
        let body = vec![9u8; 10_000];
        fs::write(dir.join("big.bin.tmp"), vec![1u8; 20_000]).unwrap();
        let (url, seen) = serve_ranges(body.clone(), true, 1);
        let dest = dir.join("big.bin");
        download_file_resumable(&url, &dest, 10_000, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        assert_eq!(seen.lock().unwrap()[0], None);
    }

    #[test]
    fn is_installed_checks_size() {
        let dir = tmp_dir("inst");
        let spec = ModelSpec::find("tiny").unwrap();
        assert!(!spec.is_installed(&dir));
        fs::write(spec.path_in(&dir), b"short").unwrap();
        assert!(!spec.is_installed(&dir));
    }

    /// Реальная загрузка tiny (78 МБ) с Hugging Face. Нужна сеть.
    /// Запуск: `cargo test real_tiny_download -- --ignored`.
    #[test]
    #[ignore]
    fn real_tiny_download() {
        let dir = tmp_dir("real");
        let path =
            download_model("tiny", &dir, &AtomicBool::new(false), &mut |_, _| {}).unwrap();
        assert!(ModelSpec::find("tiny").unwrap().is_installed(&dir));
        assert!(path.is_file());
    }
}
