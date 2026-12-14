//! Запуск и остановка `llama-server` как дочернего процесса.
//!
//! Сервер слушает только `127.0.0.1` на свободном порту. Падение модели не роняет приложение:
//! это отдельный процесс, а ошибки запуска возвращаются значением. При уничтожении
//! `LlamaServer` процесс убивается (kill on drop).

use std::fmt;
use std::fs::File;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::transcribe::whisper::DeviceMode;

/// Сколько ждать готовности модели (загрузка гигабайтов в видеопамять занимает время).
pub const READY_TIMEOUT: Duration = Duration::from_secs(180);

#[derive(Debug)]
pub enum ServerError {
    /// Нет исполняемого файла нужной сборки.
    NotFound(PathBuf),
    /// Процесс не запустился.
    Spawn(io::Error),
    /// Процесс завершился, не став готовым: код и конец журнала.
    Exited { code: Option<i32>, log_tail: String },
    /// Не стал готовым за отведённое время.
    NotReady(Duration),
    /// Запрошен «Только GPU», а сборки с CUDA нет.
    NoCudaBuild,
    Io(io::Error),
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(p) => write!(f, "не найден llama-server: {}", p.display()),
            Self::Spawn(e) => write!(f, "не удалось запустить llama-server: {e}"),
            Self::Exited { code, log_tail } => {
                let code = code.map_or("неизвестен".to_string(), |c| c.to_string());
                write!(f, "llama-server завершился (код {code}): {log_tail}")
            }
            Self::NotReady(d) => write!(f, "llama-server не стал готов за {} с", d.as_secs()),
            Self::NoCudaBuild if cfg!(target_os = "macos") => write!(f, "сборка llama-server с Metal недоступна (нужен Apple Silicon)"),
            Self::NoCudaBuild => write!(f, "сборка llama-server с CUDA не найдена"),
            Self::Io(e) => write!(f, "ошибка диска: {e}"),
        }
    }
}

impl std::error::Error for ServerError {}

impl From<io::Error> for ServerError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Свободный порт на `127.0.0.1`. Между проверкой и запуском сервера порт теоретически
/// может занять другой процесс; запуск тогда завершится ошибкой, а не зависнет.
pub fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// Какую сборку llama-server запускать.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    Cuda,
    Cpu,
}

/// На macOS ускоренная сборка — Metal (историческое имя Cuda сохранено для API).
/// Официальный macOS x64-архив не содержит Metal backend.
pub fn gpu_supported() -> bool {
    !cfg!(target_os = "macos") || cfg!(target_arch = "aarch64")
}

impl Build {
    /// Подкаталог рядом с приложением, где лежит сборка.
    pub fn dir_name(self) -> &'static str {
        match self {
            // Один официальный arm64 runtime содержит и CPU, и Metal backend.
            // Режим выбирают аргументы сервера, а не повторная установка архива.
            Self::Cuda if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") => "llama-cpu",
            Self::Cuda if cfg!(target_os = "macos") => "llama-metal",
            Self::Cuda => "llama-cuda",
            Self::Cpu => "llama-cpu",
        }
    }

}

#[cfg(windows)]
pub const EXE_NAME: &str = "llama-server.exe";
#[cfg(not(windows))]
pub const EXE_NAME: &str = "llama-server";

/// Путь к `llama-server` нужной сборки в каталоге `base` (рядом с приложением).
pub fn exe_path(base: &Path, build: Build) -> PathBuf {
    base.join(build.dir_name()).join(EXE_NAME)
}

/// Порядок запуска сборок по настройке устройства, отдельно от процессов ради тестов.
/// `start(build)` пробует запустить; возвращает результат и сборку.
/// - «Только CPU»: только CPU-сборка;
/// - «Только GPU»: только CUDA-сборка, без отката;
/// - «Авто»: CUDA, при любой ошибке запуска CPU (если CPU-сборки нет, вернётся первая ошибка).
pub fn start_by_mode<T>(
    mode: DeviceMode,
    has: impl Fn(Build) -> bool,
    mut start: impl FnMut(Build) -> Result<T, ServerError>,
) -> Result<(T, Build), ServerError> {
    match mode {
        DeviceMode::CpuOnly => Ok((start(Build::Cpu)?, Build::Cpu)),
        DeviceMode::GpuOnly if !gpu_supported() || !has(Build::Cuda) => Err(ServerError::NoCudaBuild),
        DeviceMode::GpuOnly => Ok((start(Build::Cuda)?, Build::Cuda)),
        DeviceMode::Auto => {
            if !gpu_supported() || !has(Build::Cuda) {
                return Ok((start(Build::Cpu)?, Build::Cpu));
            }
            match start(Build::Cuda) {
                Ok(v) => Ok((v, Build::Cuda)),
                Err(first) if has(Build::Cpu) => match start(Build::Cpu) {
                    Ok(v) => Ok((v, Build::Cpu)),
                    Err(_) => Err(first),
                },
                Err(first) => Err(first),
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub model: PathBuf,
    /// Размер контекста в токенах.
    pub ctx_size: u32,
    /// Каталог для журнала `llama-server.log`.
    pub log_dir: PathBuf,
    /// Каталог с библиотеками CUDA: для сборки CUDA он добавляется в PATH процесса.
    pub cuda_dir: Option<PathBuf>,
}

/// Аргументы командной строки `llama-server`.
pub fn server_args(cfg: &ServerConfig, port: u16, build: Build) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "-m".into(),
        cfg.model.display().to_string(),
        "-c".into(),
        cfg.ctx_size.to_string(),
        "--no-webui".into(),
        // Gemma 4 по умолчанию «рассуждает» и тратит сотни токенов до ответа (минуты на
        // ответ), для вопросов по записи рассуждения не нужны.
        "--reasoning".into(),
        "off".into(),
        // Один слот: запросы идут по одному. По умолчанию llama-server берёт четыре слота,
        // `--fit` оставляет под их кэш место в видеопамяти, и часть слоёв модели 12B уходит
        // на процессор: разбор промпта в 10 раз медленнее (замер 2026-10-26: 98 с против 10 с
        // на 7,6 тыс. токенов, RTX 5060 Ti 8 ГБ).
        "-np".into(),
        "1".into(),
    ];
    // На CUDA слои выгружаются автоматически по свободной видеопамяти (`--fit`): с `-ngl 999`
    // модель 12B на 8 ГБ не помещалась и работала в десятки раз медленнее.
    if build == Build::Cpu {
        args.extend(["-ngl".into(), "0".into()]);
        if cfg!(target_os = "macos") {
            // -ngl 0 не запрещает GPU для операций вне слоёв модели.
            args.extend(["--device".into(), "none".into(), "--no-op-offload".into()]);
        }
    }
    args
}

/// Запущенный `llama-server`.
pub struct LlamaServer {
    child: Option<Child>,
    port: u16,
}

impl LlamaServer {
    /// Запускает сервер нужной сборки из `base` и ждёт готовности.
    pub fn start(
        base: &Path,
        build: Build,
        cfg: &ServerConfig,
        timeout: Duration,
    ) -> Result<Self, ServerError> {
        let exe = exe_path(base, build);
        if !exe.is_file() {
            return Err(ServerError::NotFound(exe));
        }
        let port = free_port()?;
        let extra_path = if cfg!(windows) && build == Build::Cuda { cfg.cuda_dir.as_deref() } else { None };
        Self::start_with_path(&exe, &server_args(cfg, port, build), port, Some(&cfg.log_dir), extra_path, timeout)
    }

    /// Запускает сервер по режиму устройства с откатом «Авто» на CPU.
    pub fn start_by_device(
        base: &Path,
        mode: DeviceMode,
        cfg: &ServerConfig,
        timeout: Duration,
    ) -> Result<(Self, Build), ServerError> {
        start_by_mode(mode, |b| exe_path(base, b).is_file(), |b| Self::start(base, b, cfg, timeout))
    }

    /// Низкоуровневый запуск: произвольный процесс, который должен ответить на
    /// `GET /health` кодом 200 на `port`.
    pub fn start_with(
        program: &Path,
        args: &[String],
        port: u16,
        log_dir: Option<&Path>,
        timeout: Duration,
    ) -> Result<Self, ServerError> {
        Self::start_with_path(program, args, port, log_dir, None, timeout)
    }

    /// То же, но `extra_path` ставится первым в PATH процесса (библиотеки CUDA).
    pub fn start_with_path(
        program: &Path,
        args: &[String],
        port: u16,
        log_dir: Option<&Path>,
        extra_path: Option<&Path>,
        timeout: Duration,
    ) -> Result<Self, ServerError> {
        let mut cmd = Command::new(program);
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null());
        #[cfg(target_os = "macos")]
        if let Some(dir) = program.parent() {
            // В релизе exe и dylib лежат рядом; сохраняем @loader_path и поиск backend.
            cmd.env("GGML_BACKEND_PATH", dir);
        }
        if let Some(dir) = extra_path {
            let old = std::env::var_os("PATH").unwrap_or_default();
            let joined = std::env::join_paths(std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&old)));
            if let Ok(path) = joined {
                cmd.env("PATH", path);
            }
        }
        let log_path = log_dir.map(|d| d.join("llama-server.log"));
        match &log_path {
            Some(p) => {
                if let Some(parent) = p.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                cmd.stderr(File::create(p)?);
            }
            None => {
                cmd.stderr(Stdio::null());
            }
        }
        hide_window(&mut cmd);
        let child = cmd.spawn().map_err(ServerError::Spawn)?;
        // С этого момента процесс принадлежит `server`: при ошибке Drop его убьёт.
        let mut server = Self { child: Some(child), port };
        server.wait_ready(timeout, log_path.as_deref())?;
        Ok(server)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn wait_ready(&mut self, timeout: Duration, log: Option<&Path>) -> Result<(), ServerError> {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(2))
            .no_proxy()
            .build()
            .map_err(|e| ServerError::Io(io::Error::other(e)))?;
        let url = format!("{}/health", self.base_url());
        let start = Instant::now();
        loop {
            let child = self.child.as_mut().expect("процесс жив до остановки");
            if let Some(status) = child.try_wait()? {
                return Err(ServerError::Exited { code: status.code(), log_tail: log_tail(log) });
            }
            // 200 — готов, 503 — модель ещё загружается.
            if http.get(&url).send().map(|r| r.status().as_u16() == 200).unwrap_or(false) {
                return Ok(());
            }
            if start.elapsed() >= timeout {
                return Err(ServerError::NotReady(timeout));
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// Процесс ещё работает.
    pub fn is_running(&mut self) -> bool {
        self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    /// Останавливает процесс и дожидается его завершения. Повторный вызов безопасен.
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Последняя непустая строка журнала для сообщения об ошибке.
fn log_tail(log: Option<&Path>) -> String {
    let text = log.and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("журнал пуст").to_string()
}

#[cfg(windows)]
fn hide_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
fn hide_window(_cmd: &mut Command) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::io::{Read, Write};

    /// Подставной «llama-server»: этот же тестовый exe, запущенный на тесте `fake_llama_entry`.
    /// Без `FAKE_LLAMA_PORT` тест сразу выходит (в обычном прогоне это пустой тест).
    /// `FAKE_LLAMA_DELAY_MS` — сколько отвечать 503, `FAKE_LLAMA_EXIT` — сразу завершиться.
    #[test]
    fn fake_llama_entry() {
        let Ok(port) = std::env::var("FAKE_LLAMA_PORT") else { return };
        let delay: u64 =
            std::env::var("FAKE_LLAMA_DELAY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        if std::env::var("FAKE_LLAMA_EXIT").is_ok() {
            eprintln!("error: failed to load model");
            std::process::exit(3);
        }
        let started = Instant::now();
        let listener = TcpListener::bind(("127.0.0.1", port.parse().unwrap())).unwrap();
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let ready = started.elapsed() >= Duration::from_millis(delay);
            let (code, body) = if ready {
                ("200 OK", "{\"status\":\"ok\"}")
            } else {
                ("503 Service Unavailable", "{\"error\":\"loading\"}")
            };
            let _ = write!(
                s,
                "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    }

    fn fake(delay_ms: u64, exit: bool, timeout: Duration) -> (Result<LlamaServer, ServerError>, u16) {
        let port = free_port().unwrap();
        // Дочерний процесс наследует окружение; ставим переменные под замком, чтобы
        // параллельные тесты не перемешали их.
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: доступ к этим переменным сериализован замком.
        unsafe {
            std::env::set_var("FAKE_LLAMA_PORT", port.to_string());
            std::env::set_var("FAKE_LLAMA_DELAY_MS", delay_ms.to_string());
            if exit {
                std::env::set_var("FAKE_LLAMA_EXIT", "1");
            } else {
                std::env::remove_var("FAKE_LLAMA_EXIT");
            }
        }
        let args: Vec<String> =
            ["llm::server::tests::fake_llama_entry", "--exact", "--nocapture", "--test-threads=1"]
                .map(String::from)
                .to_vec();
        let dir = std::env::temp_dir().join(format!("rust-app-llm-{port}"));
        let r = LlamaServer::start_with(
            &std::env::current_exe().unwrap(),
            &args,
            port,
            Some(&dir),
            timeout,
        );
        unsafe {
            std::env::remove_var("FAKE_LLAMA_PORT");
            std::env::remove_var("FAKE_LLAMA_DELAY_MS");
            std::env::remove_var("FAKE_LLAMA_EXIT");
        }
        (r, port)
    }

    fn port_is_open(port: u16) -> bool {
        std::net::TcpStream::connect_timeout(
            &([127, 0, 0, 1], port).into(),
            Duration::from_millis(300),
        )
        .is_ok()
    }

    fn wait_closed(port: u16) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while port_is_open(port) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn starts_waits_for_health_and_stops_on_drop() {
        let (server, port) = fake(600, false, Duration::from_secs(30));
        let mut server = server.expect("сервер должен стать готовым после 503");
        assert_eq!(server.port(), port);
        assert!(server.base_url().starts_with("http://127.0.0.1:"));
        assert!(server.is_running());
        drop(server);
        wait_closed(port);
        assert!(!port_is_open(port));
    }

    #[test]
    fn process_that_exits_gives_exit_error_with_log_tail() {
        let (r, _) = fake(0, true, Duration::from_secs(30));
        match r {
            Err(ServerError::Exited { code, log_tail }) => {
                assert_eq!(code, Some(3));
                assert!(log_tail.contains("failed to load model"), "{log_tail}");
            }
            Err(e) => panic!("ожидалась ошибка завершения, получено {e}"),
            Ok(_) => panic!("сервер не должен был стать готовым"),
        }
    }

    #[test]
    fn never_ready_server_times_out_and_is_killed() {
        let (r, port) = fake(10 * 60 * 1000, false, Duration::from_millis(700));
        assert!(matches!(r, Err(ServerError::NotReady(_))));
        wait_closed(port);
        assert!(!port_is_open(port), "процесс после тайм-аута остался жить");
    }

    #[test]
    fn missing_executable_is_not_found_and_missing_program_is_spawn_error() {
        let cfg =
            ServerConfig { model: "m.gguf".into(), ctx_size: 4096, log_dir: std::env::temp_dir(), cuda_dir: None };
        let r = LlamaServer::start(
            Path::new("нет-такого-каталога"),
            Build::Cpu,
            &cfg,
            Duration::from_secs(1),
        );
        assert!(matches!(r, Err(ServerError::NotFound(_))));
        let r = LlamaServer::start_with(
            Path::new("нет-программы.exe"),
            &[],
            1,
            None,
            Duration::from_secs(1),
        );
        assert!(matches!(r, Err(ServerError::Spawn(_))));
    }

    #[test]
    fn free_ports_differ_and_are_usable() {
        let a = free_port().unwrap();
        let l = TcpListener::bind(("127.0.0.1", a)).unwrap();
        let b = free_port().unwrap();
        assert_ne!(a, b);
        drop(l);
    }

    #[test]
    fn args_bind_loopback_and_set_gpu_layers() {
        let cfg = ServerConfig { model: "m.gguf".into(), ctx_size: 8192, log_dir: ".".into(), cuda_dir: None };
        let joined = server_args(&cfg, 5555, Build::Cpu).join(" ");
        assert!(joined.contains("--host 127.0.0.1 --port 5555"));
        assert!(joined.contains("-m m.gguf") && joined.contains("-c 8192"));
        assert!(joined.contains("-np 1"), "один слот, иначе слои модели уходят на процессор");
        assert!(joined.contains("-ngl 0"));
        let cuda = server_args(&cfg, 1, Build::Cuda).join(" ");
        assert!(!cuda.contains("-ngl"), "для CUDA слои подбираются автоматически");
        assert!(cuda.contains("--reasoning off") && joined.contains("--reasoning off"));
        let p = exe_path(Path::new("base"), Build::Cuda);
        assert!(p.to_string_lossy().contains(Build::Cuda.dir_name()));
        assert!(p.to_string_lossy().ends_with(EXE_NAME));
    }

    #[test]
    fn runtime_directories_preserve_windows_and_share_macos_arm64() {
        assert_eq!(Build::Cpu.dir_name(), "llama-cpu");
        if cfg!(target_os = "macos") && cfg!(target_arch = "aarch64") {
            assert_eq!(exe_path(Path::new("base"), Build::Cpu), exe_path(Path::new("base"), Build::Cuda));
            let cfg = ServerConfig { model: "m.gguf".into(), ctx_size: 4096, log_dir: ".".into(), cuda_dir: None };
            let cpu = server_args(&cfg, 1, Build::Cpu);
            let gpu = server_args(&cfg, 1, Build::Cuda);
            assert!(cpu.windows(2).any(|a| a == ["--device", "none"]));
            assert!(cpu.iter().any(|a| a == "--no-op-offload"));
            assert!(!gpu.iter().any(|a| a == "--device" || a == "--no-op-offload" || a == "-ngl"));
        } else if !cfg!(target_os = "macos") {
            assert_eq!(Build::Cuda.dir_name(), "llama-cuda");
            assert_ne!(Build::Cpu.dir_name(), Build::Cuda.dir_name());
        }
    }

    fn fail() -> Result<(), ServerError> {
        Err(ServerError::NotReady(Duration::from_secs(1)))
    }

    #[test]
    fn mode_cpu_only_uses_only_cpu_build() {
        let tried = RefCell::new(vec![]);
        let r = start_by_mode(
            DeviceMode::CpuOnly,
            |_| true,
            |b| {
                tried.borrow_mut().push(b);
                Ok(())
            },
        );
        assert_eq!(r.unwrap().1, Build::Cpu);
        assert_eq!(*tried.borrow(), vec![Build::Cpu]);
    }

    #[test]
    fn mode_gpu_only_has_no_fallback() {
        if !gpu_supported() {
            assert!(matches!(start_by_mode(DeviceMode::GpuOnly, |_| true, |_| Ok(())), Err(ServerError::NoCudaBuild)));
            return;
        }
        let r = start_by_mode(
            DeviceMode::GpuOnly,
            |_| true,
            |b| if b == Build::Cuda { fail() } else { Ok(()) },
        );
        assert!(matches!(r, Err(ServerError::NotReady(_))));
        let r = start_by_mode(DeviceMode::GpuOnly, |b| b == Build::Cpu, |_| Ok(()));
        assert!(matches!(r, Err(ServerError::NoCudaBuild)));
        let r = start_by_mode(DeviceMode::GpuOnly, |_| true, |_| Ok(()));
        assert_eq!(r.unwrap().1, Build::Cuda);
    }

    #[test]
    fn mode_auto_falls_back_to_cpu_only_when_cuda_fails_or_is_missing() {
        if !gpu_supported() {
            assert_eq!(start_by_mode(DeviceMode::Auto, |_| true, |_| Ok(())).unwrap().1, Build::Cpu);
            return;
        }
        let r = start_by_mode(DeviceMode::Auto, |_| true, |_| Ok(()));
        assert_eq!(r.unwrap().1, Build::Cuda);
        let r = start_by_mode(
            DeviceMode::Auto,
            |_| true,
            |b| if b == Build::Cuda { fail() } else { Ok(()) },
        );
        assert_eq!(r.unwrap().1, Build::Cpu);
        let r = start_by_mode(DeviceMode::Auto, |b| b == Build::Cpu, |b| {
            assert_eq!(b, Build::Cpu);
            Ok(())
        });
        assert_eq!(r.unwrap().1, Build::Cpu);
        // CUDA упала, CPU-сборки нет: ошибка CUDA.
        let r = start_by_mode(DeviceMode::Auto, |b| b == Build::Cuda, |_| fail());
        assert!(matches!(r, Err(ServerError::NotReady(_))));
        // Обе упали: возвращается первая ошибка.
        let r = start_by_mode(DeviceMode::Auto, |_| true, |_| fail());
        assert!(r.is_err());
    }
}
