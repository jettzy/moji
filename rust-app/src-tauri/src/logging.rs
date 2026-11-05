//! Журнал `tracing` в `app.log` каталога данных.
//!
//! Файл дописывается. Если при старте он больше `MAX_LOG_BYTES`, прежний уезжает в
//! `app.log.old`, а запись начинается с чистого файла: журнал не растёт бесконечно.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Размер, после которого журнал при старте сдвигается в `.old`.
pub const MAX_LOG_BYTES: u64 = 5 * 1024 * 1024;

/// Переносит `path` в `<path>.old`, если файл больше `max`. Возвращает, был ли перенос.
pub fn rotate_if_large(path: &Path, max: u64) -> io::Result<bool> {
    match fs::metadata(path) {
        Ok(m) if m.len() > max => {
            let mut old = path.as_os_str().to_owned();
            old.push(".old");
            let old = PathBuf::from(old);
            let _ = fs::remove_file(&old);
            fs::rename(path, old)?;
            Ok(true)
        }
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Писатель в один общий файл для всех потоков.
#[derive(Clone)]
struct SharedFile(Arc<Mutex<File>>);

impl Write for SharedFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).flush()
    }
}

/// Подключает журнал. Повторный вызов (второй подписчик) возвращает ошибку.
/// `debug` включает подробный уровень: сообщения ggml и CUDA, шаги конвейера.
pub fn init(path: &Path, debug: bool) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    rotate_if_large(path, MAX_LOG_BYTES)?;
    let file = SharedFile(Arc::new(Mutex::new(
        OpenOptions::new().create(true).append(true).open(path)?,
    )));
    tracing_subscriber::fmt()
        .with_writer(move || file.clone())
        .with_ansi(false)
        .with_max_level(if debug { tracing::Level::DEBUG } else { tracing::Level::INFO })
        .try_init()?;
    // Сообщения whisper.cpp и ggml (имя видеокарты, нехватка памяти) попадают в тот же журнал.
    whisper_rs::install_logging_hooks();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("log-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn rotates_only_large_files() {
        let dir = temp("rotate");
        let log = dir.join("app.log");
        assert!(!rotate_if_large(&log, 10).unwrap(), "нет файла: переносить нечего");
        fs::write(&log, "коротко").unwrap();
        assert!(!rotate_if_large(&log, 100).unwrap());
        assert!(log.exists());
        fs::write(&dir.join("app.log.old"), "ещё старее").unwrap();
        assert!(rotate_if_large(&log, 3).unwrap());
        assert!(!log.exists());
        assert_eq!(fs::read_to_string(dir.join("app.log.old")).unwrap(), "коротко");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn init_writes_events_to_file() {
        let dir = temp("init");
        let log = dir.join("app.log");
        init(&log, false).unwrap();
        tracing::info!("проверка журнала");
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.contains("проверка журнала"), "в журнале: {text:?}");
        assert!(init(&log, false).is_err(), "второй подписчик не ставится");
        let _ = fs::remove_dir_all(&dir);
    }
}
