//! Расшифровка через whisper-rs: сегменты с временными метками и язык,
//! выбор устройства (GPU или CPU), прогресс и отмена.
//!
//! Вход: моно 16 кГц `f32` (см. `audio::decode`). Вызовы блокирующие и долгие,
//! выполнять в рабочем потоке.

use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperError,
    get_lang_str,
};

/// Собран ли whisper.cpp с поддержкой CUDA или Metal.
pub const GPU_BUILD: bool = cfg!(feature = "cuda") || cfg!(all(target_os = "macos", feature = "metal"));

/// CUDA требует загруженных cuBLAS, Metal использует системный GPU-бэкенд macOS.
/// Оба отключаются после аварии на видеокарте (см. `diagnostics`).
pub fn gpu_available() -> bool {
    super::gpu_policy::available(
        cfg!(feature = "cuda"),
        cfg!(all(target_os = "macos", feature = "metal")),
        crate::gpu_runtime::loaded(),
        crate::gpu_runtime::blocked(),
    )
}

/// Число потоков для расшифровки на процессоре. whisper.cpp по умолчанию берёт не больше четырёх,
/// из-за этого на многоядерном процессоре расшифровка идёт в разы дольше нужного.
fn cpu_threads() -> i32 {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 16) as i32
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    /// Начало и конец в миллисекундах от начала записи.
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    /// Номер говорящего (с нуля); `None`, если диаризация не выполнялась
    /// или для сегмента не нашлось реплики.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    /// Код языка ("ru"): заданный или определённый моделью.
    pub language: Option<String>,
    pub segments: Vec<Segment>,
}

/// Выбор устройства в настройках.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceMode {
    /// Пробовать GPU, при ошибке инициализации перейти на CPU.
    #[default]
    Auto,
    /// Только GPU: ошибка без отката.
    GpuOnly,
    CpuOnly,
}

/// Устройство, на котором реально загружена модель.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Device {
    Gpu,
    Cpu,
}

impl fmt::Display for Device {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gpu => "GPU",
            Self::Cpu => "CPU",
        })
    }
}

/// Прогресс расшифровки.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Progress {
    pub percent: i32,
    pub device: Device,
}

#[derive(Debug)]
pub enum TranscribeError {
    /// Не удалось загрузить модель (нет файла, повреждён, нет памяти).
    Load(String),
    /// Запрошен «Только GPU», но сборка без GPU.
    NoGpuBuild,
    Whisper(String),
    /// Нет отсчётов для расшифровки.
    EmptyAudio,
    Cancelled,
}

impl fmt::Display for TranscribeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Load(e) => write!(f, "не удалось загрузить модель: {e}"),
            Self::NoGpuBuild if crate::gpu_runtime::blocked() => write!(
                f,
                "видеокарта отключена: прошлая расшифровка на ней оборвалась. Включите её в «Настройках», раздел «Диагностика», или выберите «Процессор»"
            ),
            Self::NoGpuBuild => write!(
                f,
                "видеокарта недоступна: нет библиотек CUDA. Скачайте их в «Настройках», раздел «Модели и компоненты»"
            ),
            Self::Whisper(e) => write!(f, "ошибка расшифровки: {e}"),
            Self::EmptyAudio => write!(f, "нечего расшифровывать: звук пустой"),
            Self::Cancelled => write!(f, "расшифровка отменена"),
        }
    }
}

impl std::error::Error for TranscribeError {}

fn whisper_err(e: WhisperError) -> TranscribeError {
    TranscribeError::Whisper(e.to_string())
}

/// Параметры одного запуска.
#[derive(Default)]
pub struct RunOptions {
    /// Код языка ("ru") или `None` для автоопределения.
    pub language: Option<String>,
    /// Флаг отмены: whisper проверяет его в процессе работы.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Вызывается с процентом выполнения и устройством.
    pub on_progress: Option<Box<dyn FnMut(Progress)>>,
}

/// Порядок выбора устройства, отдельно от whisper ради проверки в тестах.
/// `load(use_gpu)` загружает модель; возвращается результат и выбранное устройство.
fn load_by_mode<T>(
    mode: DeviceMode,
    gpu_build: bool,
    mut load: impl FnMut(bool) -> Result<T, TranscribeError>,
) -> Result<(T, Device), TranscribeError> {
    match mode {
        DeviceMode::CpuOnly => Ok((load(false)?, Device::Cpu)),
        DeviceMode::GpuOnly if !gpu_build => Err(TranscribeError::NoGpuBuild),
        DeviceMode::GpuOnly => Ok((load(true)?, Device::Gpu)),
        DeviceMode::Auto if !gpu_build => Ok((load(false)?, Device::Cpu)),
        DeviceMode::Auto => match load(true) {
            Ok(v) => Ok((v, Device::Gpu)),
            // Ошибка инициализации GPU: откат на CPU. Если не грузится и на CPU,
            // вернётся ошибка второй попытки.
            Err(e) => {
                tracing::warn!("видеокарта не подошла, модель грузится на процессор: {e}");
                Ok((load(false)?, Device::Cpu))
            }
        },
    }
}

/// Загруженная модель. Создание дорогое (гигабайты), хранить и переиспользовать.
pub struct Transcriber {
    ctx: WhisperContext,
    device: Device,
}

impl Transcriber {
    /// Загружает модель по режиму устройства.
    ///
    /// Устройство в результате — то, на которое запрошена загрузка и она не вернула ошибку.
    /// Если whisper.cpp сам тихо откатится на CPU внутри успешной загрузки, это не видно
    /// из whisper-rs; проверяется вручную (D5).
    pub fn load(model_path: &Path, mode: DeviceMode) -> Result<Self, TranscribeError> {
        let started = Instant::now();
        let gpu = gpu_available();
        tracing::info!(model = %model_path.display(), ?mode, gpu_available = gpu, "загрузка модели whisper");
        let (ctx, device) = load_by_mode(mode, gpu, |use_gpu| {
            let mut params = WhisperContextParameters::default();
            params.use_gpu(use_gpu);
            WhisperContext::new_with_params(model_path, params)
                .map_err(|e| TranscribeError::Load(e.to_string()))
        })
        .inspect_err(|e| tracing::error!("модель whisper не загружена: {e}"))?;
        tracing::info!(%device, ms = started.elapsed().as_millis() as u64, "модель whisper загружена");
        Ok(Self { ctx, device })
    }

    pub fn device(&self) -> Device {
        self.device
    }

    /// Расшифровывает `samples`.
    pub fn transcribe(
        &self,
        samples: &[f32],
        opts: RunOptions,
    ) -> Result<Transcript, TranscribeError> {
        if samples.is_empty() {
            return Err(TranscribeError::EmptyAudio);
        }
        let cancelled = || opts.cancel.as_ref().is_some_and(|c| c.load(Ordering::Relaxed));
        if cancelled() {
            return Err(TranscribeError::Cancelled);
        }
        let mut state = self.ctx.create_state().map_err(whisper_err)?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_language(Some(opts.language.as_deref().unwrap_or("auto")));
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        if self.device == Device::Cpu {
            params.set_n_threads(cpu_threads());
        }

        let device = self.device;
        let started = Instant::now();
        let audio_sec = samples.len() / crate::audio::SAMPLE_RATE as usize;
        tracing::info!(%device, audio_sec, "расшифровка начата");
        let mut on_progress = opts.on_progress;
        let mut logged = -1;
        // whisper.cpp сообщает прогресс только после каждого окна в 30 секунд звука, поэтому на
        // медленном процессоре первые проценты появляются через минуты. В журнале это видно по времени.
        params.set_progress_callback_safe(move |percent| {
            if percent / 10 != logged / 10 {
                logged = percent;
                tracing::info!(percent, secs = started.elapsed().as_secs(), "прогресс расшифровки");
            }
            if let Some(cb) = on_progress.as_mut() {
                cb(Progress { percent, device });
            }
        });
        if let Some(flag) = opts.cancel.clone() {
            // whisper-rs 0.16.0: переходник abort-колбэка читает указатель как `F`, а лежит там
            // `Box<dyn FnMut>`. Поэтому в качестве `F` передаём сам `Box<dyn FnMut>`: с обычным
            // замыканием колбэк читал мусор и прерывал расшифровку ошибкой «failed to encode».
            let abort: Box<dyn FnMut() -> bool> = Box::new(move || flag.load(Ordering::Relaxed));
            params.set_abort_callback_safe::<_, Box<dyn FnMut() -> bool>>(abort);
        }

        let run = state.full(params, samples);
        let secs = started.elapsed().as_secs();
        if cancelled() {
            tracing::info!(secs, "расшифровка отменена");
            return Err(TranscribeError::Cancelled);
        }
        run.inspect_err(|e| tracing::error!(secs, "расшифровка не удалась: {e}")).map_err(whisper_err)?;
        tracing::info!(secs, "расшифровка закончена");

        // whisper иногда ставит конец последнего сегмента за пределы записи.
        let total_ms = samples.len() as u64 * 1000 / crate::audio::SAMPLE_RATE as u64;
        let detected = get_lang_str(state.full_lang_id_from_state()).map(str::to_string);
        let segments = state
            .as_iter()
            .filter_map(|seg| {
                let text = seg.to_str_lossy().ok()?.trim().to_string();
                if text.is_empty() {
                    return None;
                }
                Some(Segment {
                    start_ms: centis_to_ms(seg.start_timestamp()).min(total_ms),
                    end_ms: centis_to_ms(seg.end_timestamp()).min(total_ms),
                    text,
                    speaker: None,
                })
            })
            .collect();

        Ok(Transcript { language: opts.language.or(detected), segments })
    }
}

/// whisper отдаёт метки в сотых долях секунды.
fn centis_to_ms(centis: i64) -> u64 {
    centis.max(0) as u64 * 10
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn centiseconds_become_milliseconds() {
        assert_eq!(centis_to_ms(0), 0);
        assert_eq!(centis_to_ms(150), 1500);
        assert_eq!(centis_to_ms(-5), 0);
    }

    #[test]
    fn missing_model_is_load_error() {
        let r = Transcriber::load(Path::new("нет-модели.bin"), DeviceMode::CpuOnly);
        assert!(matches!(r, Err(TranscribeError::Load(_))));
    }

    fn fail() -> Result<(), TranscribeError> {
        Err(TranscribeError::Load("gpu".into()))
    }

    #[test]
    fn cpu_only_never_tries_gpu() {
        let seen = Cell::new(Vec::new());
        let r = load_by_mode(DeviceMode::CpuOnly, true, |gpu| {
            let mut v = seen.take();
            v.push(gpu);
            seen.set(v);
            Ok(())
        });
        assert_eq!(r.unwrap().1, Device::Cpu);
        assert_eq!(seen.take(), vec![false]);
    }

    #[test]
    fn auto_uses_gpu_when_it_loads() {
        let r = load_by_mode(DeviceMode::Auto, true, |_| Ok(()));
        assert_eq!(r.unwrap().1, Device::Gpu);
    }

    #[test]
    fn auto_falls_back_to_cpu_on_gpu_failure() {
        let r = load_by_mode(DeviceMode::Auto, true, |gpu| if gpu { fail() } else { Ok(()) });
        assert_eq!(r.unwrap().1, Device::Cpu);
    }

    #[test]
    fn auto_reports_error_if_cpu_fails_too() {
        let r = load_by_mode(DeviceMode::Auto, true, |_| fail());
        assert!(matches!(r, Err(TranscribeError::Load(_))));
    }

    #[test]
    fn auto_without_gpu_build_uses_cpu_directly() {
        let calls = Cell::new(0);
        let r = load_by_mode(DeviceMode::Auto, false, |gpu| {
            assert!(!gpu);
            calls.set(calls.get() + 1);
            Ok(())
        });
        assert_eq!(r.unwrap().1, Device::Cpu);
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn gpu_only_has_no_fallback() {
        let r = load_by_mode(DeviceMode::GpuOnly, true, |gpu| if gpu { fail() } else { Ok(()) });
        assert!(matches!(r, Err(TranscribeError::Load(_))));
        let r = load_by_mode(DeviceMode::GpuOnly, false, |_| Ok(()));
        assert!(matches!(r, Err(TranscribeError::NoGpuBuild)));
        let r = load_by_mode(DeviceMode::GpuOnly, true, |_| Ok(()));
        assert_eq!(r.unwrap().1, Device::Gpu);
    }

    #[test]
    fn device_mode_serializes_as_snake_case() {
        assert_eq!(serde_json::to_string(&DeviceMode::GpuOnly).unwrap(), "\"gpu_only\"");
        assert_eq!(serde_json::from_str::<DeviceMode>("\"cpu_only\"").unwrap(), DeviceMode::CpuOnly);
        assert_eq!(DeviceMode::default(), DeviceMode::Auto);
    }

    /// Загрузка модели и звука для реальных тестов. Нужны `WHISPER_TEST_MODEL`
    /// (путь к ggml-tiny.bin) и `WHISPER_TEST_AUDIO` (любой аудиофайл, берутся
    /// первые 20 секунд; нужен ffmpeg).
    fn real_inputs() -> (String, Vec<f32>) {
        use crate::audio;
        use std::time::Duration;

        let model = std::env::var("WHISPER_TEST_MODEL").expect("WHISPER_TEST_MODEL");
        let audio_path = std::env::var("WHISPER_TEST_AUDIO").expect("WHISPER_TEST_AUDIO");
        let ffmpeg = audio::locate_ffmpeg().expect("ffmpeg");
        let wav = std::env::temp_dir().join(format!("whisper-test-{}-{:?}.wav", std::process::id(), std::thread::current().id()));
        audio::clip(&ffmpeg, Path::new(&audio_path), 0.0, 20.0, &wav, Duration::from_secs(120))
            .unwrap();
        let samples = audio::decode(&ffmpeg, &wav, Duration::from_secs(120)).unwrap();
        let _ = std::fs::remove_file(&wav);
        (model, samples)
    }

    /// Реальная расшифровка на tiny (CPU) с прогрессом.
    /// Запуск: `cargo test real_tiny_transcription -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_tiny_transcription() {
        use std::rc::Rc;
        let (model, samples) = real_inputs();
        let t = Transcriber::load(Path::new(&model), DeviceMode::CpuOnly).unwrap();
        assert_eq!(t.device(), Device::Cpu);

        let seen: Rc<Cell<Option<Progress>>> = Rc::new(Cell::new(None));
        let seen2 = Rc::clone(&seen);
        let out = t
            .transcribe(
                &samples,
                RunOptions {
                    on_progress: Some(Box::new(move |p| seen2.set(Some(p)))),
                    // Колбэк отмены установлен, но не срабатывает: так работает приложение.
                    cancel: Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false))),
                    ..Default::default()
                },
            )
            .unwrap();
        for s in &out.segments {
            println!("[{} - {}] {}", s.start_ms, s.end_ms, s.text);
        }
        assert!(out.language.is_some());
        assert!(!out.segments.is_empty());
        assert!(out.segments.windows(2).all(|w| w[0].start_ms <= w[1].start_ms));
        assert!(out.segments.iter().all(|s| s.end_ms >= s.start_ms));
        let p = seen.get().expect("прогресс не вызывался");
        assert_eq!(p.device, Device::Cpu);
        assert!(p.percent > 0);
    }

    /// Расшифровка на GPU (режим «Только GPU»). Проверка устройства глазами:
    /// в выводе `--nocapture` должны быть строки ggml про CUDA и имя видеокарты.
    /// Запуск: `cargo test real_tiny_gpu -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_tiny_gpu() {
        let (model, samples) = real_inputs();
        let t = Transcriber::load(Path::new(&model), DeviceMode::GpuOnly).unwrap();
        assert_eq!(t.device(), Device::Gpu);
        let out = t.transcribe(&samples, RunOptions::default()).unwrap();
        for s in &out.segments {
            println!("GPU [{} - {}] {}", s.start_ms, s.end_ms, s.text);
        }
        assert!(!out.segments.is_empty());
    }

    /// Отмена посреди расшифровки на tiny: флаг ставится из колбэка прогресса.
    #[test]
    #[ignore]
    fn real_tiny_cancel() {
        let (model, samples) = real_inputs();
        let t = Transcriber::load(Path::new(&model), DeviceMode::CpuOnly).unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let c2 = Arc::clone(&cancel);
        let r = t.transcribe(
            &samples,
            RunOptions {
                cancel: Some(cancel),
                on_progress: Some(Box::new(move |_| c2.store(true, Ordering::Relaxed))),
                ..Default::default()
            },
        );
        assert!(matches!(r, Err(TranscribeError::Cancelled)), "{r:?}");
    }
}
