//! Диаризация через sherpa-onnx и сопоставление говорящих с сегментами whisper.
//!
//! Вход: моно 16 кГц `f32`. Вызовы блокирующие, выполнять в рабочем потоке.

use std::fmt;
use std::path::Path;

use sherpa_onnx::{
    FastClusteringConfig, OfflineSpeakerDiarization, OfflineSpeakerDiarizationConfig,
    OfflineSpeakerSegmentationModelConfig, OfflineSpeakerSegmentationPyannoteModelConfig,
    SpeakerEmbeddingExtractorConfig,
};

use crate::transcribe::whisper::{Segment, Transcript};

/// Реплика одного говорящего. Номера говорящих с нуля, их присваивает sherpa-onnx
/// (порядок не связан с порядком появления).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeakerTurn {
    pub start_ms: u64,
    pub end_ms: u64,
    pub speaker: u32,
}

/// Сколько говорящих в записи.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Speakers {
    /// Определяется по порогу кластеризации.
    #[default]
    Auto,
    /// Задано пользователем (не меньше 1).
    Exactly(u32),
}

#[derive(Debug)]
pub enum DiarizeError {
    /// Не удалось создать диаризатор: нет файла модели или она повреждена.
    Init(String),
    /// Нет отсчётов.
    EmptyAudio,
    Process,
    /// Модели диаризации не скачаны.
    ModelsMissing,
}

impl fmt::Display for DiarizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Init(m) => write!(f, "не удалось запустить разделение по говорящим: {m}"),
            Self::EmptyAudio => write!(f, "нечего разделять: звук пустой"),
            Self::Process => write!(f, "разделение по говорящим не удалось"),
            Self::ModelsMissing => {
                write!(f, "модели разделения по говорящим не скачаны")
            }
        }
    }
}

impl std::error::Error for DiarizeError {}

/// Порог кластеризации по умолчанию: меньше значение, больше говорящих.
/// Подобран на записях с известным числом людей (E5): диалог из двух человек даёт верные 2
/// при 0,85–0,95 (при 0,5 — 7, при 0,7 — 3), синтетический диалог двух голосов — 2 при 0,5–0,85,
/// при 0,9 голоса сливаются. Модель CAM++ лучше wespeaker resnet34: та сливает двух собеседников.
pub const DEFAULT_THRESHOLD: f32 = 0.85;

/// Параметры кластеризации из выбора пользователя: `num_clusters = -1` значит «автоматически».
fn clustering(speakers: Speakers, threshold: f32) -> FastClusteringConfig {
    FastClusteringConfig {
        num_clusters: match speakers {
            Speakers::Auto => -1,
            Speakers::Exactly(n) => n.max(1) as i32,
        },
        threshold,
        compute_confidence: false,
    }
}

pub struct Diarizer {
    inner: OfflineSpeakerDiarization,
}

impl Diarizer {
    /// Создаёт диаризатор по путям моделей из `diarize::models`.
    pub fn new(
        segmentation: &Path,
        embedding: &Path,
        speakers: Speakers,
        threshold: f32,
        threads: i32,
    ) -> Result<Self, DiarizeError> {
        let path = |p: &Path| {
            p.to_str().map(str::to_string).ok_or_else(|| DiarizeError::Init("путь не UTF-8".into()))
        };
        let config = OfflineSpeakerDiarizationConfig {
            segmentation: OfflineSpeakerSegmentationModelConfig {
                pyannote: OfflineSpeakerSegmentationPyannoteModelConfig {
                    model: Some(path(segmentation)?),
                    ..Default::default()
                },
                num_threads: threads,
                ..Default::default()
            },
            embedding: SpeakerEmbeddingExtractorConfig {
                model: Some(path(embedding)?),
                num_threads: threads,
                ..Default::default()
            },
            clustering: clustering(speakers, threshold),
            ..Default::default()
        };
        let inner = OfflineSpeakerDiarization::create(&config).ok_or_else(|| {
            DiarizeError::Init("модели не загрузились (проверьте файлы в models/diarize)".into())
        })?;
        Ok(Self { inner })
    }

    /// Разделяет запись по говорящим. Реплики отсортированы по началу.
    pub fn diarize(&self, samples: &[f32]) -> Result<Vec<SpeakerTurn>, DiarizeError> {
        if samples.is_empty() {
            return Err(DiarizeError::EmptyAudio);
        }
        debug_assert_eq!(self.inner.sample_rate(), crate::audio::SAMPLE_RATE as i32);
        let result = self.inner.process(samples).ok_or(DiarizeError::Process)?;
        Ok(result
            .sort_by_start_time()
            .into_iter()
            .map(|s| SpeakerTurn {
                start_ms: (s.start.max(0.0) * 1000.0) as u64,
                end_ms: (s.end.max(0.0) * 1000.0) as u64,
                speaker: s.speaker.max(0) as u32,
            })
            .collect())
    }
}

/// Для каждого сегмента whisper выбирает говорящего с наибольшим суммарным перекрытием.
/// Если перекрытия нет ни с одной репликой, говорящий не назначается (`None`).
/// При равенстве выигрывает говорящий с меньшим номером.
pub fn assign_speakers(segments: &[Segment], turns: &[SpeakerTurn]) -> Vec<Option<u32>> {
    segments
        .iter()
        .map(|seg| {
            let mut best: Option<(u64, u32)> = None;
            let mut speakers: Vec<u32> = turns.iter().map(|t| t.speaker).collect();
            speakers.sort_unstable();
            speakers.dedup();
            for sp in speakers {
                let overlap: u64 = turns
                    .iter()
                    .filter(|t| t.speaker == sp)
                    .map(|t| overlap_ms(seg.start_ms, seg.end_ms, t.start_ms, t.end_ms))
                    .sum();
                if overlap > 0 && best.is_none_or(|(o, _)| overlap > o) {
                    best = Some((overlap, sp));
                }
            }
            best.map(|(_, sp)| sp)
        })
        .collect()
}

/// Настройки диаризации (часть настроек приложения).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiarizeSettings {
    pub enabled: bool,
    pub speakers: Speakers,
    /// Порог кластеризации при `Speakers::Auto`: выше порог — меньше говорящих.
    pub threshold: f32,
}

impl Default for DiarizeSettings {
    /// Выключена, пока пользователь не включит: качество на русском проверяется вручную (E5).
    fn default() -> Self {
        Self { enabled: false, speakers: Speakers::Auto, threshold: DEFAULT_THRESHOLD }
    }
}

/// Размечает сегменты расшифровки говорящими. Возвращает число найденных говорящих,
/// или `None`, если диаризация выключена: расшифровка при этом остаётся как есть и
/// модели диаризации не нужны. Ошибку (например, нет моделей) вызывающий может показать
/// предупреждением и сохранить расшифровку без говорящих.
pub fn label_speakers(
    settings: DiarizeSettings,
    models_dir: &Path,
    samples: &[f32],
    transcript: &mut Transcript,
) -> Result<Option<u32>, DiarizeError> {
    if !settings.enabled {
        return Ok(None);
    }
    if !crate::diarize::models::all_installed(models_dir) {
        return Err(DiarizeError::ModelsMissing);
    }
    use crate::diarize::models::{EMBEDDING, SEGMENTATION};
    let threads = std::thread::available_parallelism().map(|n| n.get() as i32).unwrap_or(2).min(4);
    let diarizer = Diarizer::new(
        &SEGMENTATION.path_in(models_dir),
        &EMBEDDING.path_in(models_dir),
        settings.speakers,
        settings.threshold,
        threads,
    )?;
    let turns = diarizer.diarize(samples)?;
    Ok(Some(apply_speakers(transcript, &turns)))
}

/// Проставляет `speaker` сегментам по перекрытию. Возвращает число разных говорящих.
pub fn apply_speakers(transcript: &mut Transcript, turns: &[SpeakerTurn]) -> u32 {
    let labels = assign_speakers(&transcript.segments, turns);
    for (seg, label) in transcript.segments.iter_mut().zip(labels) {
        seg.speaker = label;
    }
    let mut seen: Vec<u32> = turns.iter().map(|t| t.speaker).collect();
    seen.sort_unstable();
    seen.dedup();
    seen.len() as u32
}

fn overlap_ms(a_start: u64, a_end: u64, b_start: u64, b_end: u64) -> u64 {
    a_end.min(b_end).saturating_sub(a_start.max(b_start))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start_ms: u64, end_ms: u64) -> Segment {
        Segment { start_ms, end_ms, text: "x".into(), speaker: None }
    }

    fn turn(start_ms: u64, end_ms: u64, speaker: u32) -> SpeakerTurn {
        SpeakerTurn { start_ms, end_ms, speaker }
    }

    #[test]
    fn overlap_is_zero_for_disjoint_and_touching() {
        assert_eq!(overlap_ms(0, 10, 20, 30), 0);
        assert_eq!(overlap_ms(0, 10, 10, 20), 0);
        assert_eq!(overlap_ms(0, 10, 5, 20), 5);
        assert_eq!(overlap_ms(5, 8, 0, 20), 3);
    }

    #[test]
    fn picks_speaker_with_largest_overlap() {
        let turns = [turn(0, 4000, 0), turn(4000, 10_000, 1)];
        let got = assign_speakers(&[seg(0, 3000), seg(3000, 9000), seg(2000, 6000)], &turns);
        // Третий: 2 с у говорящего 0 и 2 с у говорящего 1, при равенстве меньший номер.
        assert_eq!(got, vec![Some(0), Some(1), Some(0)]);
    }

    #[test]
    fn sums_overlap_across_several_turns_of_one_speaker() {
        let turns = [turn(0, 1000, 1), turn(2000, 3000, 1), turn(1000, 2500, 0)];
        // У говорящего 1: 1000 + 1000 = 2000, у 0: 1500.
        assert_eq!(assign_speakers(&[seg(0, 3000)], &turns), vec![Some(1)]);
    }

    #[test]
    fn no_overlap_means_no_speaker() {
        let turns = [turn(0, 1000, 0)];
        assert_eq!(assign_speakers(&[seg(5000, 6000)], &turns), vec![None]);
        assert_eq!(assign_speakers(&[seg(0, 1000)], &[]), vec![None]);
        assert!(assign_speakers(&[], &turns).is_empty());
    }

    #[test]
    fn clustering_follows_speakers_choice() {
        assert_eq!(clustering(Speakers::Auto, 0.5).num_clusters, -1);
        assert_eq!(clustering(Speakers::Exactly(3), 0.5).num_clusters, 3);
        assert_eq!(clustering(Speakers::Exactly(0), 0.5).num_clusters, 1);
        assert_eq!(clustering(Speakers::Auto, 0.7).threshold, 0.7);
    }

    fn transcript() -> Transcript {
        Transcript {
            language: Some("ru".into()),
            segments: vec![seg(0, 3000), seg(3000, 6000), seg(9000, 9500)],
        }
    }

    #[test]
    fn apply_speakers_labels_segments_and_counts_speakers() {
        let mut t = transcript();
        let turns = [turn(0, 3000, 4), turn(3000, 6500, 2)];
        assert_eq!(apply_speakers(&mut t, &turns), 2);
        let got: Vec<_> = t.segments.iter().map(|s| s.speaker).collect();
        assert_eq!(got, vec![Some(4), Some(2), None]);
    }

    #[test]
    fn disabled_diarization_leaves_transcript_untouched_and_needs_no_models() {
        let mut t = transcript();
        let before = t.clone();
        let r = label_speakers(
            DiarizeSettings::default(),
            Path::new("нет-такого-каталога"),
            &[0.0; 16],
            &mut t,
        );
        assert_eq!(r.unwrap(), None);
        assert_eq!(t, before);
        assert!(!DiarizeSettings::default().enabled);
    }

    #[test]
    fn enabled_without_models_reports_it_and_keeps_transcript() {
        let mut t = transcript();
        let before = t.clone();
        let on = DiarizeSettings { enabled: true, speakers: Speakers::Auto, threshold: DEFAULT_THRESHOLD };
        let r = label_speakers(on, Path::new("нет-такого-каталога"), &[0.0; 16], &mut t);
        assert!(matches!(r, Err(DiarizeError::ModelsMissing)));
        assert_eq!(t, before);
    }

    #[test]
    fn missing_models_is_init_error() {
        let r = Diarizer::new(Path::new("нет.onnx"), Path::new("нет2.onnx"), Speakers::Auto, DEFAULT_THRESHOLD, 1);
        assert!(matches!(r, Err(DiarizeError::Init(_))));
    }

    /// Реальная диаризация первой минуты записи. Нужны `DIARIZE_TEST_MODELS` (каталог
    /// `models`, в котором лежит `diarize/` с обеими моделями) и `WHISPER_TEST_AUDIO`.
    /// Запуск: `cargo test real_diarization -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_diarization() {
        use crate::audio;
        use crate::diarize::models::{EMBEDDING, SEGMENTATION};
        use std::time::Duration;

        let models = std::path::PathBuf::from(std::env::var("DIARIZE_TEST_MODELS").unwrap());
        let audio_path = std::env::var("WHISPER_TEST_AUDIO").unwrap();
        let ffmpeg = audio::locate_ffmpeg().unwrap();
        let wav = std::env::temp_dir().join(format!("diarize-test-{}.wav", std::process::id()));
        audio::clip(&ffmpeg, Path::new(&audio_path), 0.0, 60.0, &wav, Duration::from_secs(120))
            .unwrap();
        let samples = audio::decode(&ffmpeg, &wav, Duration::from_secs(120)).unwrap();
        let _ = std::fs::remove_file(&wav);

        for (label, speakers) in [("auto", Speakers::Auto), ("2", Speakers::Exactly(2))] {
            let d = Diarizer::new(
                &SEGMENTATION.path_in(&models),
                &EMBEDDING.path_in(&models),
                speakers,
                DEFAULT_THRESHOLD,
                2,
            )
            .unwrap();
            let turns = d.diarize(&samples).unwrap();
            let max = turns.iter().map(|t| t.speaker).max();
            let mut ids: Vec<u32> = turns.iter().map(|t| t.speaker).collect();
            ids.sort_unstable();
            ids.dedup();
            println!("{label}: {} реплик, говорящих: {} (номера {ids:?})", turns.len(), ids.len());
            for t in turns.iter().take(8) {
                println!("  {} - {} мс: говорящий {}", t.start_ms, t.end_ms, t.speaker);
            }
            assert!(!turns.is_empty());
            assert!(turns.windows(2).all(|w| w[0].start_ms <= w[1].start_ms));
            if let Speakers::Exactly(n) = speakers {
                assert!(max.unwrap() < n);
            }
        }
    }

    /// Расшифровка плюс диаризация всей записи с выводом «[мм:сс] Говорящий N: текст».
    /// Нужны `WHISPER_TEST_MODEL` (лучше small), `DIARIZE_TEST_MODELS`, `WHISPER_TEST_AUDIO`.
    /// Запуск: `cargo test real_labeled_transcript -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_labeled_transcript() {
        use crate::audio;
        use crate::transcribe::whisper::{DeviceMode, RunOptions, Transcriber};
        use std::time::Duration;

        let models = std::path::PathBuf::from(std::env::var("DIARIZE_TEST_MODELS").unwrap());
        let whisper_model = std::env::var("WHISPER_TEST_MODEL").unwrap();
        let audio_path = std::env::var("WHISPER_TEST_AUDIO").unwrap();
        let ffmpeg = audio::locate_ffmpeg().unwrap();
        let samples = audio::decode(&ffmpeg, Path::new(&audio_path), Duration::from_secs(300)).unwrap();

        let t = Transcriber::load(Path::new(&whisper_model), DeviceMode::Auto).unwrap();
        let mut transcript = t
            .transcribe(&samples, RunOptions { language: Some("ru".into()), ..Default::default() })
            .unwrap();
        let on = DiarizeSettings {
            enabled: true,
            speakers: match std::env::var("DIARIZE_TEST_SPEAKERS").ok().and_then(|s| s.parse().ok()) {
                Some(n) => Speakers::Exactly(n),
                None => Speakers::Auto,
            },
            threshold: std::env::var("DIARIZE_TEST_THRESHOLD")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(DEFAULT_THRESHOLD),
        };
        let found = label_speakers(on, &models, &samples, &mut transcript).unwrap();
        println!("говорящих найдено: {found:?}");
        for s in &transcript.segments {
            let sec = s.start_ms / 1000;
            let who = s.speaker.map_or("?".to_string(), |n| n.to_string());
            println!("[{:02}:{:02}] Говорящий {who}: {}", sec / 60, sec % 60, s.text);
        }
    }

    /// Перебор порогов: для каждого печатает число говорящих и последовательность
    /// говорящих по сегментам whisper (одна буква на сегмент). Для подбора порога на записи
    /// с известным числом людей. `DIARIZE_TEST_EMBEDDING` подменяет файл модели эмбеддингов.
    /// Запуск: `cargo test real_threshold_sweep -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_threshold_sweep() {
        use crate::audio;
        use crate::diarize::models::{EMBEDDING, SEGMENTATION};
        use crate::transcribe::whisper::{DeviceMode, RunOptions, Transcriber};
        use std::time::Duration;

        let models = std::path::PathBuf::from(std::env::var("DIARIZE_TEST_MODELS").unwrap());
        let whisper_model = std::env::var("WHISPER_TEST_MODEL").unwrap();
        let audio_path = std::env::var("WHISPER_TEST_AUDIO").unwrap();
        let embedding = std::env::var("DIARIZE_TEST_EMBEDDING")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|_| EMBEDDING.path_in(&models));
        let ffmpeg = audio::locate_ffmpeg().unwrap();
        let samples = audio::decode(&ffmpeg, Path::new(&audio_path), Duration::from_secs(300)).unwrap();
        let t = Transcriber::load(Path::new(&whisper_model), DeviceMode::Auto).unwrap();
        let base = t
            .transcribe(&samples, RunOptions { language: Some("ru".into()), ..Default::default() })
            .unwrap();
        for th in [0.5f32, 0.6, 0.7, 0.8, 0.85, 0.9, 0.95] {
            let d = Diarizer::new(&SEGMENTATION.path_in(&models), &embedding, Speakers::Auto, th, 2)
                .unwrap();
            let turns = d.diarize(&samples).unwrap();
            let mut tr = base.clone();
            let n = apply_speakers(&mut tr, &turns);
            let seq: String = tr
                .segments
                .iter()
                .map(|s| s.speaker.map_or('?', |v| char::from(b'A' + (v % 26) as u8)))
                .collect();
            println!("порог {th}: говорящих {n}: {seq}");
        }
    }
}
