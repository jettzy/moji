//! Обработка записи целиком: ffmpeg, whisper, диаризация, сохранение расшифровки.
//!
//! Моделей и ffmpeg в тестах нет, поэтому здесь проверяется только поиск исходного файла;
//! весь конвейер запускается вручную на реальной записи.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use super::{JobError, Processor, Progress, ProgressFn, Stage};
use crate::audio;
use crate::diarize::engine::{DiarizeSettings, label_speakers};
use crate::storage::{Meta, Storage};
use crate::transcribe::models::ModelSpec;
use crate::transcribe::whisper::{Device, DeviceMode, RunOptions, TranscribeError, Transcriber};

/// Предел на разбор одного файла ffmpeg.
const DECODE_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Настройки, влияющие на обработку. Берутся при каждой записи заново.
#[derive(Debug, Clone, Copy, Default)]
pub struct PipelineSettings {
    pub device: DeviceMode,
    pub diarize: DiarizeSettings,
}

pub struct Pipeline {
    storage: Storage,
    ffmpeg: PathBuf,
    /// Читает актуальные настройки перед каждой записью.
    settings: Box<dyn Fn() -> PipelineSettings + Send>,
    /// Загруженная модель, пока не сменили имя или устройство.
    /// Имя, режим и признак «библиотеки CUDA были загружены»: после их скачивания модель
    /// перезагружается, чтобы встать на видеокарту.
    loaded: Option<(String, DeviceMode, bool, Transcriber)>,
}

impl Pipeline {
    pub fn new(
        storage: Storage,
        ffmpeg: PathBuf,
        settings: impl Fn() -> PipelineSettings + Send + 'static,
    ) -> Self {
        Self { storage, ffmpeg, settings: Box::new(settings), loaded: None }
    }

    fn transcriber(&mut self, model: &str, mode: DeviceMode) -> Result<&Transcriber, JobError> {
        let gpu = crate::transcribe::whisper::gpu_available();
        let fresh = matches!(&self.loaded, Some((m, d, g, _)) if m == model && *d == mode && *g == gpu);
        if !fresh {
            let spec = ModelSpec::find(model)
                .ok_or_else(|| JobError::Failed(format!("неизвестная модель whisper: {model}")))?;
            let path = spec.path_in(&self.storage.models_dir());
            if !path.is_file() {
                return Err(JobError::Failed(format!(
                    "модель whisper {model} не скачана: скачайте её в «Настройках», раздел «Расшифровка», и нажмите «Повторить»"
                )));
            }
            self.loaded = None; // освободить память прежней модели до загрузки новой
            let t = Transcriber::load(&path, mode).map_err(|e| JobError::Failed(e.to_string()))?;
            self.loaded = Some((model.to_string(), mode, gpu, t));
        }
        Ok(&self.loaded.as_ref().expect("модель загружена выше").3)
    }
}

impl Processor for Pipeline {
    fn process(
        &mut self,
        meta: &Meta,
        cancel: &Arc<AtomicBool>,
        progress: &ProgressFn,
    ) -> Result<(), JobError> {
        let stage = |stage, percent, device| progress(Progress { stage, percent, device });
        stage(Stage::Decoding, None, None);
        let settings = (self.settings)();
        let source = find_source(&self.storage.record_dir(&meta.id).map_err(fail)?)
            .ok_or_else(|| JobError::Failed("исходный файл записи не найден".into()))?;
        let samples = audio::decode(&self.ffmpeg, &source, DECODE_TIMEOUT).map_err(fail)?;

        // Метка на диске: если процесс умрёт до конца расшифровки, при следующем запуске это будет видно.
        let intended = if settings.device != DeviceMode::CpuOnly && crate::transcribe::whisper::gpu_available() {
            Device::Gpu
        } else {
            Device::Cpu
        };
        let marker = crate::diagnostics::RunMarker::set(self.storage.root(), intended, &meta.model);
        tracing::info!(id = %meta.id, model = %meta.model, mode = ?settings.device, "обработка записи начата");
        let transcriber = self.transcriber(&meta.model, settings.device)?;
        let device = Some(transcriber.device());
        marker.update(transcriber.device(), &meta.model);
        stage(Stage::Transcribing, Some(0), device);
        let on_progress = {
            let progress = progress.clone();
            Box::new(move |p: crate::transcribe::whisper::Progress| {
                progress(Progress {
                    stage: Stage::Transcribing,
                    percent: Some(p.percent),
                    device: Some(p.device),
                })
            })
        };
        let opts = RunOptions {
            language: meta.language.clone(),
            cancel: Some(cancel.clone()),
            on_progress: Some(on_progress),
        };
        let mut transcript = transcriber.transcribe(&samples, opts).map_err(|e| match e {
            TranscribeError::Cancelled => JobError::Cancelled,
            e => fail(e),
        })?;
        drop(marker); // дальше видеокарта не нужна

        if settings.diarize.enabled {
            stage(Stage::Diarizing, None, device);
            // Модели диаризации скачиваются при первой необходимости (около 40 МБ).
            let models = self.storage.models_dir();
            if !crate::diarize::models::all_installed(&models) {
                let mut last = 0;
                let downloaded = crate::diarize::models::download_missing(&models, cancel.as_ref(), &mut |_, done, total| {
                    let percent = if total > 0 { (done * 100 / total) as i32 } else { 0 };
                    if percent != last {
                        last = percent;
                        stage(Stage::Diarizing, Some(percent), device);
                    }
                });
                if let Err(e) = downloaded {
                    tracing::warn!(id = %meta.id, "модели диаризации не скачаны: {e}");
                }
                stage(Stage::Diarizing, None, device);
            }
        }
        // Диаризация необязательна: её сбой не отменяет готовую расшифровку.
        let speakers =
            label_speakers(settings.diarize, &self.storage.models_dir(), &samples, &mut transcript)
                .unwrap_or_else(|e| {
                    tracing::warn!(id = %meta.id, "диаризация не выполнена: {e}");
                    None
                });

        stage(Stage::Saving, None, device);
        self.storage.write_transcript(&meta.id, &transcript).map_err(fail)?;
        let mut meta = self.storage.read_meta(&meta.id).map_err(fail)?;
        meta.duration_sec = Some(samples.len() as f64 / audio::SAMPLE_RATE as f64);
        meta.language = transcript.language.clone().or(meta.language);
        meta.speakers = speakers;
        // Номера говорящих определены заново, прежние имена к ним не относятся.
        meta.speaker_names.clear();
        self.storage.write_meta(&meta).map_err(fail)
    }
}

fn fail(e: impl std::fmt::Display) -> JobError {
    JobError::Failed(e.to_string())
}

/// Исходный файл записи: `source` или `source.<ext>`.
pub fn find_source(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| {
        p.is_file()
            && p.file_stem().is_some_and(|s| s == "source")
            && p.extension().is_none_or(|e| e != "tmp")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_source_with_any_extension() {
        let dir = std::env::temp_dir().join(format!("pipeline-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(find_source(&dir).is_none());
        std::fs::write(dir.join("meta.json"), "{}").unwrap();
        std::fs::write(dir.join("source.m4a"), "x").unwrap();
        assert_eq!(find_source(&dir).unwrap().file_name().unwrap(), "source.m4a");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
