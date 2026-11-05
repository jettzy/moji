//! Отладка сбоев: перехват паник и аварий, метка «расшифровка идёт», отчёт для разработчика.
//!
//! В релизной сборке `panic = "abort"`, а видеокарта может уронить процесс изнутри CUDA или ggml:
//! обычный журнал в этих случаях ничего не успевает записать. Поэтому:
//! - паника и необработанное исключение Windows пишутся в `app.log` напрямую, мимо `tracing`;
//! - `stderr` процесса (туда ggml печатает `GGML_ASSERT` перед `abort`) перенаправляется в `app.log`;
//! - перед расшифровкой ставится метка `run.marker`. Если при следующем запуске она на месте,
//!   прошлый запуск умер посреди расшифровки. Когда это было на видеокарте, она отключается
//!   (`gpu.blocked`), и расшифровка идёт на процессоре, пока пользователь её не включит.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::settings::Settings;
use crate::storage::Storage;
use crate::transcribe::whisper::Device;

const RUN_MARKER: &str = "run.marker";
const GPU_BLOCKED: &str = "gpu.blocked";
/// Сколько байт хвоста журнала попадает в отчёт.
const REPORT_LOG_BYTES: u64 = 24 * 1024;

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Дописывает строку в журнал напрямую. Работает и тогда, когда `tracing` недоступен или заблокирован.
fn raw_log(line: &str) {
    let Some(path) = LOG_PATH.get() else { return };
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{}] {line}", now_secs());
    }
}

/// Подключает перехват паник, необработанных исключений и `stderr`. Вызывать один раз при старте.
pub fn install_crash_hooks(log: &Path) {
    if LOG_PATH.set(log.to_path_buf()).is_err() {
        return;
    }
    std::panic::set_hook(Box::new(|info| {
        let place = info.location().map_or("?".to_string(), |l| format!("{}:{}", l.file(), l.line()));
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "без сообщения".into());
        let thread = std::thread::current();
        raw_log(&format!(
            "ПАНИКА в потоке «{}» ({place}): {msg}\n{}",
            thread.name().unwrap_or("без имени"),
            std::backtrace::Backtrace::force_capture()
        ));
    }));
    #[cfg(windows)]
    win::install(log);
}

#[cfg(windows)]
mod win {
    use super::raw_log;
    use std::ffi::{c_char, c_void};
    use std::path::Path;

    #[repr(C)]
    struct ExceptionRecord {
        code: u32,
        flags: u32,
        record: *mut ExceptionRecord,
        address: *mut c_void,
        n_params: u32,
        info: [usize; 15],
    }

    #[repr(C)]
    struct ExceptionPointers {
        record: *mut ExceptionRecord,
        context: *mut c_void,
    }

    type Filter = unsafe extern "system" fn(*const ExceptionPointers) -> i32;

    unsafe extern "system" {
        fn SetUnhandledExceptionFilter(filter: Option<Filter>) -> Option<Filter>;
    }

    unsafe extern "C" {
        fn __acrt_iob_func(index: u32) -> *mut c_void;
        fn freopen(path: *const c_char, mode: *const c_char, stream: *mut c_void) -> *mut c_void;
    }

    unsafe extern "system" fn on_exception(info: *const ExceptionPointers) -> i32 {
        // SAFETY: система передаёт действительный указатель на время вызова.
        if let Some(rec) = unsafe { info.as_ref().and_then(|i| i.record.as_ref()) } {
            let what = match rec.code {
                0xC000_0005 => "нарушение доступа к памяти",
                0xC000_0409 => "аварийное завершение (abort или переполнение стека)",
                0xC000_00FD => "переполнение стека",
                0xC000_0094 => "деление на ноль",
                0xC000_001D => "недопустимая инструкция процессора",
                0xE06D_7363 => "исключение C++",
                _ => "необработанное исключение",
            };
            raw_log(&format!("АВАРИЯ: {what}, код {:#010X}, адрес {:p}", rec.code, rec.address));
        }
        0 // EXCEPTION_CONTINUE_SEARCH: дальше всё как обычно, Windows завершит процесс
    }

    pub fn install(log: &Path) {
        // SAFETY: фильтр не захватывает состояние и только дописывает строку в файл.
        unsafe { SetUnhandledExceptionFilter(Some(on_exception)) };
        // У оконного приложения нет консоли, поэтому всё, что ggml и CUDA печатают в stderr
        // (в том числе причина abort), пропадает. Отправляем это в журнал.
        let Ok(path) = std::ffi::CString::new(log.to_string_lossy().as_bytes()) else { return };
        // SAFETY: строки действительны на время вызова; поток stderr принадлежит процессу.
        let ok = unsafe { !freopen(path.as_ptr(), c"a".as_ptr(), __acrt_iob_func(2)).is_null() };
        if !ok {
            raw_log("stderr не удалось перенаправить в журнал");
        }
    }
}

/// Метка «идёт расшифровка». Если процесс умер, не дойдя до `Drop`, метка остаётся на диске.
pub struct RunMarker {
    path: PathBuf,
}

impl RunMarker {
    /// Ставит метку; `device` — на чём собираются расшифровывать.
    pub fn set(root: &Path, device: Device, model: &str) -> Self {
        let marker = Self { path: root.join(RUN_MARKER) };
        marker.update(device, model);
        marker
    }

    /// Обновляет устройство, когда модель загружена и оно выяснилось окончательно.
    pub fn update(&self, device: Device, model: &str) {
        let d = if device == Device::Gpu { "gpu" } else { "cpu" };
        let _ = fs::write(&self.path, format!("{d}\n{model}\n{}\n", now_secs()));
    }
}

impl Drop for RunMarker {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Снимает метку при штатном выходе из приложения, чтобы закрытие окна посреди
/// расшифровки не сочли аварией.
pub fn clear_run_marker(root: &Path) {
    let _ = fs::remove_file(root.join(RUN_MARKER));
}

/// Итог проверки метки при запуске.
#[derive(Debug, PartialEq, Eq)]
pub enum PreviousRun {
    Clean,
    /// Расшифровка оборвалась; видеокарта отключена, если дело было на ней.
    Crashed { device: String, model: String, gpu_blocked: bool },
}

/// Смотрит, не осталась ли после прошлого запуска метка. Вызывать до первой расшифровки.
pub fn check_previous_run(root: &Path) -> PreviousRun {
    let marker = root.join(RUN_MARKER);
    let Ok(text) = fs::read_to_string(&marker) else { return PreviousRun::Clean };
    let _ = fs::remove_file(&marker);
    let mut lines = text.lines();
    let device = lines.next().unwrap_or("?").to_string();
    let model = lines.next().unwrap_or("?").to_string();
    let gpu_blocked = device == "gpu";
    if gpu_blocked {
        let _ = fs::write(
            root.join(GPU_BLOCKED),
            format!("расшифровка на видеокарте оборвалась, модель {model}\n"),
        );
    }
    PreviousRun::Crashed { device, model, gpu_blocked }
}

/// Читает признак «видеокарта отключена» и передаёт его в `gpu_runtime`.
pub fn load_gpu_block(root: &Path) {
    crate::gpu_runtime::set_blocked(root.join(GPU_BLOCKED).is_file());
}

/// Снова разрешает видеокарту.
pub fn reenable_gpu(root: &Path) -> std::io::Result<()> {
    match fs::remove_file(root.join(GPU_BLOCKED)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    crate::gpu_runtime::set_blocked(false);
    Ok(())
}

/// Сведения для экрана «Диагностика».
#[derive(Debug, Clone, serde::Serialize)]
pub struct Status {
    pub gpu_build: bool,
    pub gpu_loaded: bool,
    pub gpu_blocked: bool,
}

pub fn status() -> Status {
    Status {
        gpu_build: crate::transcribe::whisper::GPU_BUILD,
        gpu_loaded: crate::gpu_runtime::loaded(),
        gpu_blocked: crate::gpu_runtime::blocked(),
    }
}

/// Последние `max` байт файла, начиная с целой строки.
pub fn tail(path: &Path, max: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = fs::File::open(path) else { return "(журнала нет)".into() };
    let len = f.metadata().map_or(0, |m| m.len());
    let start = len.saturating_sub(max);
    if f.seek(SeekFrom::Start(start)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    match (start > 0, text.find('\n')) {
        (true, Some(i)) => text[i + 1..].to_string(),
        _ => text.into_owned(),
    }
}

/// Запускает внешнюю команду без окна консоли и ждёт не дольше `limit`.
fn run_quiet(program: &str, args: &[&str], limit: Duration) -> Option<String> {
    let program = program.to_string();
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new(program);
        cmd.args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let _ = tx.send(cmd.output());
    });
    let out = rx.recv_timeout(limit).ok()?.ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() { None } else { Some(text) }
}

fn dir_listing(dir: &Path) -> String {
    let Ok(rd) = fs::read_dir(dir) else { return "  (нет каталога)".into() };
    let mut rows: Vec<String> = rd
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| format!("  {} — {} МБ", e.file_name().to_string_lossy(), m.len() / (1024 * 1024)))
        })
        .collect();
    rows.sort();
    if rows.is_empty() { "  (пусто)".into() } else { rows.join("\n") }
}

/// Отчёт для разработчика: версия, система, видеокарта, настройки, модели, хвост журнала.
/// Текстов записей в нём нет.
pub fn report(storage: &Storage, settings: &Settings) -> String {
    let mut out = String::new();
    let mut line = |s: String| {
        out.push_str(&s);
        out.push('\n');
    };
    line(format!("Расшифровка {} (сборка {})", env!("CARGO_PKG_VERSION"), if cfg!(debug_assertions) { "debug" } else { "release" }));
    line(format!("Система: {} {}", std::env::consts::OS, std::env::consts::ARCH));
    if let Some(v) = run_quiet("cmd", &["/C", "ver"], Duration::from_secs(3)) {
        line(format!("Версия Windows: {v}"));
    }
    line(format!(
        "Потоков процессора: {}",
        std::thread::available_parallelism().map_or(0, |n| n.get())
    ));
    line(format!("whisper.cpp: {}", whisper_rs::WHISPER_CPP_VERSION));
    let st = status();
    line(format!(
        "Видеокарта: сборка с CUDA — {}, cuBLAS загружена — {}, отключена после сбоя — {}",
        yes(st.gpu_build),
        yes(st.gpu_loaded),
        yes(st.gpu_blocked)
    ));
    match run_quiet(
        "nvidia-smi",
        &["--query-gpu=name,driver_version,memory.total,memory.used,compute_cap", "--format=csv,noheader"],
        Duration::from_secs(5),
    ) {
        Some(v) => line(format!("nvidia-smi: {v}")),
        None => line("nvidia-smi: нет ответа (драйвер NVIDIA не установлен или не отвечает)".into()),
    }
    line(format!("Настройки: устройство {:?}, модель {}, язык {:?}, говорящие {}, подробный журнал {}",
        settings.device, settings.whisper_model, settings.language, yes(settings.diarize), yes(settings.debug)));
    line(format!("Каталог данных: {}", storage.root().display()));
    line("Модели:".into());
    line(dir_listing(&storage.models_dir()));
    line("Библиотеки CUDA:".into());
    line(dir_listing(&storage.cuda_dir()));
    line(format!("\n--- последние строки app.log ---\n{}", tail(&storage.log_path(), REPORT_LOG_BYTES)));
    out
}

fn yes(b: bool) -> &'static str {
    if b { "да" } else { "нет" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("diag-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn marker_removed_on_normal_finish() {
        let dir = temp("normal");
        drop(RunMarker::set(&dir, Device::Gpu, "small"));
        assert_eq!(check_previous_run(&dir), PreviousRun::Clean);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn leftover_gpu_marker_blocks_gpu() {
        let dir = temp("gpu");
        std::mem::forget(RunMarker::set(&dir, Device::Gpu, "medium"));
        let r = check_previous_run(&dir);
        assert_eq!(r, PreviousRun::Crashed { device: "gpu".into(), model: "medium".into(), gpu_blocked: true });
        assert!(dir.join(GPU_BLOCKED).is_file());
        assert_eq!(check_previous_run(&dir), PreviousRun::Clean, "метка прочитана один раз");
        reenable_gpu(&dir).unwrap();
        assert!(!dir.join(GPU_BLOCKED).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn leftover_cpu_marker_keeps_gpu() {
        let dir = temp("cpu");
        std::mem::forget(RunMarker::set(&dir, Device::Cpu, "small"));
        assert!(matches!(check_previous_run(&dir), PreviousRun::Crashed { gpu_blocked: false, .. }));
        assert!(!dir.join(GPU_BLOCKED).exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn clear_marker_on_exit_is_not_a_crash() {
        let dir = temp("exit");
        std::mem::forget(RunMarker::set(&dir, Device::Gpu, "small"));
        clear_run_marker(&dir);
        assert_eq!(check_previous_run(&dir), PreviousRun::Clean);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tail_starts_at_whole_line() {
        let dir = temp("tail");
        let f = dir.join("a.log");
        fs::write(&f, "первая\nвторая\nтретья\n").unwrap();
        assert_eq!(tail(&f, 1000), "первая\nвторая\nтретья\n");
        assert_eq!(tail(&f, 14), "третья\n");
        assert_eq!(tail(&dir.join("нет"), 10), "(журнала нет)");
        fs::remove_dir_all(&dir).unwrap();
    }
}
