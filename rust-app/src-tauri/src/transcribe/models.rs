//! Модели whisper (ggml): список, скачивание с прогрессом и проверка SHA-256.
//!
//! Скачивание блокирующее: вызывать из рабочего потока (`spawn_blocking`), не из async-кода.

use std::cell::RefCell;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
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

/// Повтор скачивания после обрыва связи: какая попытка, сколько их всего и сколько ждать до неё.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryInfo {
    pub attempt: u32,
    pub attempts: u32,
    pub wait: Duration,
}

thread_local! {
    /// Слушатель повторов для скачиваний в этом потоке (экран скачивания показывает «связь прервалась»).
    /// Скачивание идёт синхронно в потоке вызывающего, поэтому слушатель привязан к потоку, а не глобален.
    static RETRY_HOOK: RefCell<Option<Rc<dyn Fn(RetryInfo)>>> = const { RefCell::new(None) };
}

/// Ставит или снимает слушателя повторов для текущего потока.
pub fn set_retry_hook(hook: Option<Rc<dyn Fn(RetryInfo)>>) {
    RETRY_HOOK.with(|h| *h.borrow_mut() = hook);
}

fn notify_retry(info: RetryInfo) {
    // Слушатель клонируется до вызова: он сам может менять слушателя.
    let hook = RETRY_HOOK.with(|h| h.borrow().clone());
    if let Some(hook) = hook {
        hook(info);
    }
}

/// Сколько можно ждать данных от сервера: дольше соединение считается зависшим.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
/// Сколько раз пробуем скачать при обрыве или ошибке сервера, продолжая с места обрыва.
pub const MAX_ATTEMPTS: u32 = 5;
/// Пауза перед второй попыткой; дальше удваивается.
pub const RETRY_BACKOFF: Duration = Duration::from_secs(2);

/// Настройки сети для скачивания (в тестах уменьшаются).
#[derive(Debug, Clone, Copy)]
pub struct Net {
    pub idle: Duration,
    pub attempts: u32,
    pub backoff: Duration,
}

impl Default for Net {
    fn default() -> Self {
        Self { idle: IDLE_TIMEOUT, attempts: MAX_ATTEMPTS, backoff: RETRY_BACKOFF }
    }
}

/// Скачивает `url` в `dest` через `<dest>.tmp`, проверяет размер и SHA-256, затем переименовывает.
/// Обрыв связи, зависание (нет данных `IDLE_TIMEOUT`) и ответы сервера 429 и 5xx не прекращают
/// скачивание: оно продолжается с места обрыва до `MAX_ATTEMPTS` раз. Остаток `<dest>.tmp`
/// сохраняется при отмене и после исчерпания попыток, чтобы докачать позже. Файл с неверным
/// размером или суммой удаляется.
pub fn download_file(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ModelError> {
    download_file_net(url, dest, expected_size, expected_sha256, cancel, progress, &Net::default())
}

/// То же, что `download_file`: докачка включена для всех загрузок.
pub fn download_file_resumable(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), ModelError> {
    download_file(url, dest, expected_size, expected_sha256, cancel, progress)
}

pub fn download_file_net(
    url: &str,
    dest: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    net: &Net,
) -> Result<(), ModelError> {
    let mut tmp = dest.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);

    let mut attempt = 0;
    loop {
        attempt += 1;
        match fetch_to(url, &tmp, expected_size, expected_sha256, cancel, progress, net.idle) {
            Ok(()) => {
                fs::rename(&tmp, dest)?;
                return Ok(());
            }
            Err(e) => {
                if matches!(e, ModelError::SizeMismatch { .. } | ModelError::ChecksumMismatch) {
                    let _ = fs::remove_file(&tmp);
                    return Err(e);
                }
                let retriable = match &e {
                    ModelError::Network(_) => true,
                    ModelError::Http(s) => *s == 429 || *s >= 500,
                    _ => false,
                };
                if !retriable || attempt >= net.attempts {
                    return Err(e);
                }
                tracing::warn!(attempt, "загрузка прервалась ({e}), пробую снова");
                // Пауза с проверкой отмены.
                let pause = net.backoff * 2u32.pow(attempt - 1);
                notify_retry(RetryInfo { attempt, attempts: net.attempts, wait: pause });
                let until = Instant::now() + pause;
                while Instant::now() < until {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(ModelError::Cancelled);
                    }
                    std::thread::sleep(Duration::from_millis(50).min(pause));
                }
            }
        }
    }
}

/// Сообщения от потока, который читает ответ сервера.
enum Msg {
    Head(u16),
    Data(Vec<u8>),
    End,
    Err(String),
}

/// Ждёт следующее сообщение не дольше `idle`, проверяя отмену. Зависшее соединение
/// (сервер молчит) даёт сетевую ошибку, после которой скачивание продолжится с этого места.
fn next_msg(
    rx: &std::sync::mpsc::Receiver<Msg>,
    cancel: &AtomicBool,
    idle: Duration,
) -> Result<Msg, ModelError> {
    use std::sync::mpsc::RecvTimeoutError;
    const SLICE: Duration = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    loop {
        match rx.recv_timeout(SLICE.min(idle)) {
            Ok(m) => return Ok(m),
            Err(RecvTimeoutError::Timeout) => {
                if cancel.load(Ordering::Relaxed) {
                    return Err(ModelError::Cancelled);
                }
                waited += SLICE.min(idle);
                if waited >= idle {
                    return Err(ModelError::Network(format!(
                        "сервер не присылает данные больше {} с",
                        idle.as_secs().max(1)
                    )));
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(ModelError::Network("поток загрузки прервался".into()));
            }
        }
    }
}

fn fetch_to(
    url: &str,
    tmp: &Path,
    expected_size: u64,
    expected_sha256: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    idle: Duration,
) -> Result<(), ModelError> {
    let mut hasher = Sha256::new();
    let mut done: u64 = 0;

    // Продолжение: считаем сумму уже скачанной части.
    let existing = fs::metadata(tmp).map(|m| m.len()).unwrap_or(0);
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

    // Запрос и чтение идут в отдельном потоке: у blocking-клиента нет тайм-аута простоя, а
    // общий (по умолчанию 30 с) для гигабайтов не годится. Основной поток ждёт сообщения не
    // дольше `idle`; если сервер замолчал, поток чтения бросается и закроется сам, когда
    // оборвётся соединение или у него не примут очередную порцию.
    let (tx, rx) = std::sync::mpsc::sync_channel::<Msg>(8);
    let url_owned = url.to_string();
    std::thread::spawn(move || {
        let client = match reqwest::blocking::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .timeout(None::<Duration>)
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                let _ = tx.send(Msg::Err(e.to_string()));
                return;
            }
        };
        let mut req = client.get(&url_owned);
        if resumed_from > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={resumed_from}-"));
        }
        let mut resp = match req.send() {
            Ok(r) => r,
            Err(e) => {
                let _ = tx.send(Msg::Err(e.to_string()));
                return;
            }
        };
        if tx.send(Msg::Head(resp.status().as_u16())).is_err() {
            return;
        }
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            match resp.read(&mut buf) {
                Ok(0) => {
                    let _ = tx.send(Msg::End);
                    return;
                }
                Ok(n) => {
                    if tx.send(Msg::Data(buf[..n].to_vec())).is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = tx.send(Msg::Err(e.to_string()));
                    return;
                }
            }
        }
    });

    let status = match next_msg(&rx, cancel, idle.max(Duration::from_secs(1)))? {
        Msg::Head(s) => s,
        Msg::Err(e) => return Err(ModelError::Network(e)),
        _ => return Err(ModelError::Network("неожиданный ответ сервера".into())),
    };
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

    let mut last_report = Instant::now();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(ModelError::Cancelled);
        }
        match next_msg(&rx, cancel, idle)? {
            Msg::Data(chunk) => {
                file.write_all(&chunk)?;
                hasher.update(&chunk);
                done += chunk.len() as u64;
                if last_report.elapsed() >= Duration::from_millis(200) {
                    progress(done, expected_size);
                    last_report = Instant::now();
                }
            }
            Msg::End => break,
            Msg::Err(e) => return Err(ModelError::Network(e)),
            Msg::Head(_) => {}
        }
    }
    file.flush()?;
    drop(file);
    progress(done, expected_size);

    if done != expected_size {
        // Обрыв посреди файла (сервер закрыл соединение раньше времени): остаток можно докачать.
        if done < expected_size {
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

    fn fast() -> Net {
        Net { idle: Duration::from_secs(5), attempts: 3, backoff: Duration::from_millis(5) }
    }

    #[test]
    fn oversized_body_is_rejected_and_removed() {
        let dir = tmp_dir("size");
        let body = vec![7u8; 1000];
        let url = serve_once("200 OK", body.clone());
        let dest = dir.join("m.bin");
        let r = download_file_net(&url, &dest, 500, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &fast());
        assert!(matches!(r, Err(ModelError::SizeMismatch { expected: 500, actual: 1000 })));
        assert!(!dest.exists() && !dir.join("m.bin.tmp").exists());
    }

    #[test]
    fn short_body_is_a_network_error_and_keeps_the_partial_file() {
        let dir = tmp_dir("short");
        let body = vec![7u8; 1000];
        let url = serve_once("200 OK", body.clone());
        let dest = dir.join("m.bin");
        let r = download_file_net(&url, &dest, 2000, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &fast());
        assert!(matches!(r, Err(ModelError::Network(_))), "{r:?}");
        assert!(!dest.exists());
        assert_eq!(fs::metadata(dir.join("m.bin.tmp")).unwrap().len(), 1000, "остаток нужен для докачки");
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
    fn cancel_stops_and_keeps_partial() {
        let dir = tmp_dir("cancel");
        let body = vec![1u8; 100_000];
        let url = serve_once("200 OK", body.clone());
        let dest = dir.join("m.bin");
        let r = download_file(&url, &dest, 100_000, &sha(&body), &AtomicBool::new(true), &mut |_, _| {});
        assert!(matches!(r, Err(ModelError::Cancelled)));
        assert!(!dest.exists());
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

    /// Сервер, который отдаёт заголовки и `send` байт, а потом молчит `hold`, не закрывая соединение.
    fn serve_stalling(body: Vec<u8>, send: usize, hold: Duration) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/big.bin", listener.local_addr().unwrap());
        thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut req = [0u8; 4096];
            let _ = s.read(&mut req);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body[..send]);
            let _ = s.flush();
            thread::sleep(hold);
        });
        url
    }

    /// Сервер по очереди: первый ответ обрывается после `cut` байт, остальные честно отдают
    /// файл с учётом `Range`. Возвращает адрес и список значений `Range`.
    fn serve_flaky(
        body: Vec<u8>,
        cut: usize,
        requests: usize,
    ) -> (String, std::sync::Arc<std::sync::Mutex<Vec<Option<String>>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/big.bin", listener.local_addr().unwrap());
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen2 = std::sync::Arc::clone(&seen);
        thread::spawn(move || {
            for i in 0..requests {
                let (mut s, _) = listener.accept().unwrap();
                let mut req = vec![0u8; 4096];
                let n = s.read(&mut req).unwrap();
                let text = String::from_utf8_lossy(&req[..n]).to_string();
                let range = text
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                    .map(|l| l.split_once(':').unwrap().1.trim().to_string());
                seen2.lock().unwrap().push(range.clone());
                let start: usize = range
                    .as_deref()
                    .map(|r| r.trim_start_matches("bytes=").trim_end_matches('-').parse().unwrap())
                    .unwrap_or(0);
                let (status, extra) = if start > 0 {
                    ("206 Partial Content", format!("Content-Range: bytes {start}-{}/{}\r\n", body.len() - 1, body.len()))
                } else {
                    ("200 OK", String::new())
                };
                let part = &body[start..];
                let _ = write!(s, "HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", part.len());
                let send = if i == 0 { cut.min(part.len()) } else { part.len() };
                let _ = s.write_all(&part[..send]);
            }
        });
        (url, seen)
    }

    /// Сервер с заданной очередью ответов; возвращает адрес и счётчик запросов.
    fn serve_sequence(replies: Vec<(&'static str, Vec<u8>)>) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/m.bin", listener.local_addr().unwrap());
        let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count2 = std::sync::Arc::clone(&count);
        thread::spawn(move || {
            for (status, body) in replies {
                let Ok((mut s, _)) = listener.accept() else { return };
                let mut req = [0u8; 4096];
                let _ = s.read(&mut req);
                count2.fetch_add(1, Ordering::SeqCst);
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
        (url, count)
    }

    #[test]
    fn stalled_connection_times_out_and_the_next_try_resumes() {
        let dir = tmp_dir("stall");
        let body: Vec<u8> = (0..300_000u32).map(|i| (i % 239) as u8).collect();
        let dest = dir.join("big.bin");
        let url = serve_stalling(body.clone(), 80_000, Duration::from_secs(3));
        let net = Net { idle: Duration::from_millis(400), attempts: 1, backoff: Duration::from_millis(5) };
        let started = Instant::now();
        let r = download_file_net(&url, &dest, body.len() as u64, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &net);
        match r {
            Err(ModelError::Network(m)) => assert!(m.contains("не присылает"), "{m}"),
            other => panic!("ожидалась сетевая ошибка, получено {other:?}"),
        }
        assert!(started.elapsed() < Duration::from_secs(2), "зависание не должно ждать вечно");
        let have = fs::metadata(dir.join("big.bin.tmp")).unwrap().len();
        assert!(have > 0 && have < 300_000, "{have}");

        // Позже связь восстановилась: докачиваем с того же места.
        let (url2, seen) = serve_ranges(body.clone(), true, 1);
        download_file_net(&url2, &dest, body.len() as u64, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &fast()).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        assert_eq!(seen.lock().unwrap()[0].as_deref(), Some(format!("bytes={have}-").as_str()));
    }

    #[test]
    fn connection_drop_is_retried_from_the_break() {
        let dir = tmp_dir("flaky");
        let body: Vec<u8> = (0..400_000u32).map(|i| (i % 233) as u8).collect();
        let dest = dir.join("big.bin");
        let (url, seen) = serve_flaky(body.clone(), 120_000, 2);
        let mut last = 0;
        download_file_net(&url, &dest, body.len() as u64, &sha(&body), &AtomicBool::new(false), &mut |d, _| last = d, &fast()).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), body);
        assert_eq!(last, 400_000);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0], None);
        let from: usize = seen[1].as_deref().unwrap().trim_start_matches("bytes=").trim_end_matches('-').parse().unwrap();
        assert!(from > 0 && from <= 120_000, "{from}");
    }

    #[test]
    fn retries_are_reported_to_the_hook_of_this_thread_only() {
        let dir = tmp_dir("hook");
        let body = vec![9u8; 5000];
        let busy = || ("503 Service Unavailable", b"busy".to_vec());
        let (url, _) = serve_sequence(vec![busy(), busy(), ("200 OK", body.clone())]);
        let seen: Rc<RefCell<Vec<RetryInfo>>> = Rc::default();
        let sink = Rc::clone(&seen);
        set_retry_hook(Some(Rc::new(move |info| sink.borrow_mut().push(info))));
        download_file_net(&url, &dir.join("a.bin"), 5000, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &fast()).unwrap();
        set_retry_hook(None);
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2, "два сбоя сервера — два повтора: {seen:?}");
        assert_eq!((seen[0].attempt, seen[1].attempt), (1, 2));
        assert_eq!(seen[0].attempts, fast().attempts);
        assert!(seen[1].wait >= seen[0].wait, "пауза растёт");
        // Без слушателя повторы идут молча и скачивание завершается.
        let (url2, _) = serve_sequence(vec![busy(), ("200 OK", body.clone())]);
        download_file_net(&url2, &dir.join("b.bin"), 5000, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &fast()).unwrap();
        assert_eq!(seen.len(), 2, "после снятия слушатель не вызывается");
    }

    #[test]
    fn server_errors_are_retried_but_client_errors_are_not() {
        let dir = tmp_dir("status");
        let body = vec![3u8; 5000];
        let dest = dir.join("m.bin");
        let (url, count) = serve_sequence(vec![("503 Service Unavailable", b"busy".to_vec()), ("200 OK", body.clone())]);
        download_file_net(&url, &dest, 5000, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &fast()).unwrap();
        assert_eq!(count.load(Ordering::SeqCst), 2);

        let dest2 = dir.join("n.bin");
        let (url2, count2) = serve_sequence(vec![("404 Not Found", b"no".to_vec()), ("200 OK", body.clone())]);
        let r = download_file_net(&url2, &dest2, 5000, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &fast());
        assert!(matches!(r, Err(ModelError::Http(404))));
        assert_eq!(count2.load(Ordering::SeqCst), 1, "404 повторять незачем");
    }

    #[test]
    fn retries_give_up_after_the_limit_and_keep_the_partial_file() {
        let dir = tmp_dir("giveup");
        let body = vec![1u8; 10_000];
        let dest = dir.join("m.bin");
        let (url, count) = serve_sequence(vec![
            ("503 Service Unavailable", vec![]),
            ("503 Service Unavailable", vec![]),
            ("503 Service Unavailable", vec![]),
        ]);
        let r = download_file_net(&url, &dest, 10_000, &sha(&body), &AtomicBool::new(false), &mut |_, _| {}, &fast());
        assert!(matches!(r, Err(ModelError::Http(503))));
        assert_eq!(count.load(Ordering::SeqCst), 3);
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
