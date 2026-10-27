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

use crate::diarize::models::{EMBEDDING, SEGMENTATION};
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
    let threads = std::thread::available_parallelism().map(|n| n.get() as i32).unwrap_or(2).min(4);
    let diarizer = Diarizer::new(
        &SEGMENTATION.path_in(models_dir),
        &EMBEDDING.path_in(models_dir),
        settings.speakers,
        settings.threshold,
        threads,
    )?;
    let mut turns = diarizer.diarize(samples)?;
    if settings.speakers == Speakers::Auto {
        // Кластеризация sherpa-onnx иногда делит один голос на двух «говорящих» (интонация,
        // громкость): сверяем голоса целиком и объединяем похожие.
        match VoiceComparer::new(&EMBEDDING.path_in(models_dir), threads) {
            Ok(cmp) => turns = merge_similar_speakers(&turns, &cmp.voices(samples, &turns), MERGE_SIMILARITY),
            Err(e) => tracing::warn!("сверка голосов пропущена: {e}"),
        }
    }
    Ok(Some(apply_speakers(transcript, &turns)))
}

/// Голоса со сходством выше этого считаются одним человеком. Замер на встрече двух человек
/// на 23 минуты (N2, `real_voice_similarity`): sherpa-onnx дала трёх говорящих, у двух
/// «половин» одного рассказчика сходство 0,92, у разных людей 0,33–0,38. Порог посередине.
pub const MERGE_SIMILARITY: f32 = 0.65;
/// Сколько звука каждого говорящего брать для отпечатка голоса: самые длинные реплики.
const VOICE_SAMPLE_MS: u64 = 60_000;
/// Реплики короче не берутся в отпечаток: в них мало голоса и много чужих краёв.
const VOICE_MIN_TURN_MS: u64 = 1_500;

/// Отпечатки голосов по репликам: модель эмбеддингов говорящего (та же, что у диаризации).
pub struct VoiceComparer {
    extractor: sherpa_onnx::SpeakerEmbeddingExtractor,
}

impl VoiceComparer {
    pub fn new(embedding: &Path, threads: i32) -> Result<Self, DiarizeError> {
        let model = embedding.to_str().ok_or_else(|| DiarizeError::Init("путь не UTF-8".into()))?;
        let extractor = sherpa_onnx::SpeakerEmbeddingExtractor::create(&SpeakerEmbeddingExtractorConfig {
            model: Some(model.to_string()),
            num_threads: threads,
            ..Default::default()
        })
        .ok_or_else(|| DiarizeError::Init("модель голосов не загрузилась".into()))?;
        Ok(Self { extractor })
    }

    /// Нормированный отпечаток куска звука или `None`, если звука мало.
    fn embed(&self, samples: &[f32]) -> Option<Vec<f32>> {
        let stream = self.extractor.create_stream()?;
        stream.accept_waveform(crate::audio::SAMPLE_RATE as i32, samples);
        stream.input_finished();
        if !self.extractor.is_ready(&stream) {
            return None;
        }
        self.extractor.compute(&stream).map(normalize)
    }

    /// Средний отпечаток голоса каждого говорящего по его самым длинным репликам.
    /// Говорящий без пригодных реплик в ответ не попадает.
    pub fn voices(&self, samples: &[f32], turns: &[SpeakerTurn]) -> Vec<Voice> {
        let rate = crate::audio::SAMPLE_RATE as u64;
        let mut speakers: Vec<u32> = turns.iter().map(|t| t.speaker).collect();
        speakers.sort_unstable();
        speakers.dedup();
        let mut out = Vec::new();
        for sp in speakers {
            let mut own: Vec<&SpeakerTurn> =
                turns.iter().filter(|t| t.speaker == sp && t.end_ms - t.start_ms >= VOICE_MIN_TURN_MS).collect();
            own.sort_by_key(|t| std::cmp::Reverse(t.end_ms - t.start_ms));
            let mut sum: Vec<f32> = Vec::new();
            let mut used = 0;
            for t in own {
                if used >= VOICE_SAMPLE_MS {
                    break;
                }
                let from = (t.start_ms * rate / 1000) as usize;
                let to = ((t.end_ms * rate / 1000) as usize).min(samples.len());
                let Some(e) = samples.get(from..to).and_then(|s| self.embed(s)) else { continue };
                if sum.is_empty() {
                    sum = vec![0.0; e.len()];
                }
                // Вес реплики — её длина: в длинной голос слышен надёжнее.
                let w = (t.end_ms - t.start_ms) as f32;
                sum.iter_mut().zip(&e).for_each(|(s, x)| *s += w * x);
                used += t.end_ms - t.start_ms;
            }
            if !sum.is_empty() {
                out.push(Voice { speaker: sp, embedding: normalize(sum), speech_ms: used });
            }
        }
        out
    }
}

/// Отпечаток голоса одного говорящего.
#[derive(Debug, Clone)]
pub struct Voice {
    pub speaker: u32,
    pub embedding: Vec<f32>,
    /// Сколько звука вошло в отпечаток.
    pub speech_ms: u64,
}

fn normalize(mut v: Vec<f32>) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
    v
}

fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Объединяет говорящих с похожими голосами: пока есть пара со сходством выше `threshold`,
/// самая похожая пара сливается в того, кого слышно дольше. Возвращает реплики с новыми номерами.
pub fn merge_similar_speakers(turns: &[SpeakerTurn], voices: &[Voice], threshold: f32) -> Vec<SpeakerTurn> {
    let mut groups: Vec<Voice> = voices.to_vec();
    let mut renamed: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    loop {
        let mut best: Option<(f32, usize, usize)> = None;
        for i in 0..groups.len() {
            for j in i + 1..groups.len() {
                let s = cosine(&groups[i].embedding, &groups[j].embedding);
                if s > threshold && best.is_none_or(|(b, _, _)| s > b) {
                    best = Some((s, i, j));
                }
            }
        }
        let Some((_, i, j)) = best else { break };
        let (keep, gone) = if groups[i].speech_ms >= groups[j].speech_ms { (i, j) } else { (j, i) };
        let (a, b) = (groups[keep].clone(), groups[gone].clone());
        let (wa, wb) = (a.speech_ms as f32, b.speech_ms as f32);
        groups[keep].embedding =
            normalize(a.embedding.iter().zip(&b.embedding).map(|(x, y)| wa * x + wb * y).collect());
        groups[keep].speech_ms += b.speech_ms;
        renamed.insert(b.speaker, a.speaker);
        groups.remove(gone);
    }
    let resolve = |mut s: u32| {
        while let Some(&n) = renamed.get(&s) {
            s = n;
        }
        s
    };
    turns.iter().map(|t| SpeakerTurn { speaker: resolve(t.speaker), ..*t }).collect()
}

/// Куски короче этого не считаются отдельной репликой (шум, «угу», ошибка границы).
const MIN_PIECE_MS: u64 = 1200;
/// Говорящий, которого слышно меньше этого времени суммарно, считается шумом.
const NOISE_MIN_MS: u64 = 1500;
/// Паузу между репликами одного говорящего короче этой склеиваем.
const MERGE_GAP_MS: u64 = 600;

/// Проставляет `speaker` сегментам по перекрытию; говорящие нумеруются с нуля по порядку появления. Сегмент, в котором говорили двое
/// (whisper режет по паузам, а не по смене говорящего), делится на части по границам реплик.
/// Возвращает число разных говорящих.
pub fn apply_speakers(transcript: &mut Transcript, turns: &[SpeakerTurn]) -> u32 {
    let turns = drop_noise_speakers(turns);
    let segments = std::mem::take(&mut transcript.segments);
    transcript.segments = segments.into_iter().flat_map(|seg| split_segment(seg, &turns)).collect();
    // Номера sherpa-onnx произвольны (бывает 0 и 8): нумеруем по порядку появления в записи.
    let mut order: Vec<u32> = Vec::new();
    for seg in &mut transcript.segments {
        if let Some(raw) = seg.speaker {
            let n = order.iter().position(|&o| o == raw).unwrap_or_else(|| {
                order.push(raw);
                order.len() - 1
            });
            seg.speaker = Some(n as u32);
        }
    }
    order.len() as u32
}

/// Перенумеровывает говорящих по порядку появления (0, 1, …), например после того, как
/// пользователь объединил двоих, и переносит имена на новые номера. Возвращает число
/// говорящих и имена (`names[i]` — имя говорящего `i`, пустые хвосты отброшены).
pub fn renumber(segments: &mut [Segment], names: &[String]) -> (u32, Vec<String>) {
    let mut order: Vec<u32> = Vec::new();
    for seg in segments.iter_mut() {
        if let Some(old) = seg.speaker {
            let n = order.iter().position(|&o| o == old).unwrap_or_else(|| {
                order.push(old);
                order.len() - 1
            });
            seg.speaker = Some(n as u32);
        }
    }
    let mut renamed: Vec<String> =
        order.iter().map(|&old| names.get(old as usize).cloned().unwrap_or_default()).collect();
    while renamed.last().is_some_and(String::is_empty) {
        renamed.pop();
    }
    (order.len() as u32, renamed)
}

/// Говорящие, которых слышно совсем мало, — обычно шум или кашель, принятые за человека.
/// Их реплики убираем, чтобы в записи с одним лектором не появлялось девять «участников».
fn drop_noise_speakers(turns: &[SpeakerTurn]) -> Vec<SpeakerTurn> {
    let mut total: std::collections::BTreeMap<u32, u64> = std::collections::BTreeMap::new();
    for t in turns {
        *total.entry(t.speaker).or_default() += t.end_ms.saturating_sub(t.start_ms);
    }
    let all: u64 = total.values().sum();
    let floor = (all / 20).max(NOISE_MIN_MS); // 5% всей речи, но не меньше NOISE_MIN_MS
    turns.iter().filter(|t| total[&t.speaker] >= floor).copied().collect()
}

/// Делит сегмент на части по сменам говорящего. Без смены возвращает сегмент с одним говорящим.
fn split_segment(seg: Segment, turns: &[SpeakerTurn]) -> Vec<Segment> {
    let single = |seg: Segment| {
        let speaker = assign_speakers(std::slice::from_ref(&seg), turns)[0];
        vec![Segment { speaker, ..seg }]
    };

    // Реплики внутри сегмента по порядку; наложение отдаём той, что началась раньше.
    let mut clipped: Vec<(u64, u64, u32)> = turns
        .iter()
        .filter(|t| overlap_ms(seg.start_ms, seg.end_ms, t.start_ms, t.end_ms) > 0)
        .map(|t| (t.start_ms.max(seg.start_ms), t.end_ms.min(seg.end_ms), t.speaker))
        .collect();
    clipped.sort_by_key(|c| (c.0, c.1));
    let mut pieces: Vec<(u64, u64, u32)> = Vec::new();
    for (start, end, speaker) in clipped {
        match pieces.last_mut() {
            Some(last) if last.2 == speaker && start <= last.1 + MERGE_GAP_MS => last.1 = last.1.max(end),
            Some(last) => {
                let start = start.max(last.1);
                if end > start {
                    pieces.push((start, end, speaker));
                }
            }
            None => pieces.push((start, end, speaker)),
        }
    }
    // Короткие вставки выбрасываем (их время достанется соседям), затем склеиваем одинаковых соседей.
    pieces.retain(|p| p.1 - p.0 >= MIN_PIECE_MS);
    let mut merged: Vec<(u64, u64, u32)> = Vec::new();
    for p in pieces {
        match merged.last_mut() {
            Some(last) if last.2 == p.2 => last.1 = p.1,
            _ => merged.push(p),
        }
    }
    if merged.len() < 2 || !seg.text.contains(char::is_whitespace) {
        return single(seg);
    }

    // Границы частей: середина паузы между репликами; крайние совпадают с границами сегмента.
    let total = (seg.end_ms - seg.start_ms).max(1);
    let mut cuts: Vec<u64> = merged.windows(2).map(|w| (w[0].1 + w[1].0) / 2).collect();
    cuts.dedup();
    let mut bounds = vec![seg.start_ms];
    bounds.extend(cuts);
    bounds.push(seg.end_ms);

    // Текст делится пропорционально времени, по границе слова.
    let chars: Vec<char> = seg.text.chars().collect();
    let mut text_cuts = vec![0usize];
    for b in &bounds[1..bounds.len() - 1] {
        let ideal = ((b - seg.start_ms) as f64 / total as f64 * chars.len() as f64).round() as usize;
        let at = nearest_space(&chars, ideal.clamp(1, chars.len().saturating_sub(1)));
        text_cuts.push(at.max(*text_cuts.last().unwrap()));
    }
    text_cuts.push(chars.len());

    let mut out = Vec::new();
    for (i, piece) in merged.iter().enumerate() {
        let text: String = chars[text_cuts[i]..text_cuts[i + 1]].iter().collect::<String>().trim().to_string();
        if text.is_empty() {
            continue;
        }
        out.push(Segment { start_ms: bounds[i], end_ms: bounds[i + 1], text, speaker: Some(piece.2) });
    }
    if out.is_empty() { single(seg) } else { out }
}

/// Ближайший к `idx` пробел (индекс первого символа после него); без пробелов — `idx`.
fn nearest_space(chars: &[char], idx: usize) -> usize {
    (0..chars.len())
        .filter(|&i| i > 0 && chars[i - 1].is_whitespace() && !chars[i].is_whitespace())
        .min_by_key(|&i| i.abs_diff(idx))
        .unwrap_or(idx)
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
        assert_eq!(got, vec![Some(0), Some(1), None]);
    }

    #[test]
    fn segment_with_two_speakers_is_split_at_the_turn() {
        let mut t = Transcript {
            language: None,
            segments: vec![Segment { start_ms: 0, end_ms: 10_000, text: "раз два три четыре пять шесть семь восемь девять десять".into(), speaker: None }],
        };
        let turns = [turn(0, 4900, 0), turn(5100, 10_000, 1)];
        assert_eq!(apply_speakers(&mut t, &turns), 2);
        assert_eq!(t.segments.len(), 2);
        assert_eq!((t.segments[0].speaker, t.segments[1].speaker), (Some(0), Some(1)));
        assert_eq!((t.segments[0].start_ms, t.segments[0].end_ms), (0, 5000));
        assert_eq!((t.segments[1].start_ms, t.segments[1].end_ms), (5000, 10_000));
        let joined = format!("{} {}", t.segments[0].text, t.segments[1].text);
        assert_eq!(joined, "раз два три четыре пять шесть семь восемь девять десять");
        assert!(t.segments[0].text.starts_with("раз") && t.segments[1].text.ends_with("десять"));
    }

    #[test]
    fn noise_speakers_are_dropped() {
        let mut t = Transcript {
            language: None,
            segments: vec![seg(0, 20_000), seg(20_000, 40_000), seg(40_000, 41_500)],
        };
        // Говорящий 0 — основной, 1 слышно 1,5 с (шум), 2 слышно 18 с.
        let turns = [turn(0, 20_000, 0), turn(20_000, 38_000, 2), turn(40_000, 41_500, 1)];
        assert_eq!(apply_speakers(&mut t, &turns), 2);
        let got: Vec<_> = t.segments.iter().map(|s| s.speaker).collect();
        assert_eq!(got, vec![Some(0), Some(1), None]);
    }

    #[test]
    fn short_interjection_does_not_split_a_segment() {
        let mut t = Transcript {
            language: None,
            segments: vec![Segment { start_ms: 0, end_ms: 10_000, text: "один длинный рассказ про что-то важное".into(), speaker: None }],
        };
        // Реплика другого говорящего 0,5 с: «угу».
        let turns = [turn(0, 4000, 0), turn(4000, 4500, 1), turn(4500, 10_000, 0)];
        apply_speakers(&mut t, &turns);
        assert_eq!(t.segments.len(), 1);
        assert_eq!(t.segments[0].speaker, Some(0));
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

    /// Сходство голосов между говорящими после кластеризации и число говорящих после
    /// объединения при разных порогах сходства. Нужны `DIARIZE_TEST_MODELS` и `WHISPER_TEST_AUDIO`.
    /// Запуск: `cargo test real_voice_similarity -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_voice_similarity() {
        use crate::audio;
        use std::time::Duration;

        let models = std::path::PathBuf::from(std::env::var("DIARIZE_TEST_MODELS").unwrap());
        let audio_path = std::env::var("WHISPER_TEST_AUDIO").unwrap();
        let ffmpeg = audio::locate_ffmpeg().unwrap();
        let samples = audio::decode(&ffmpeg, Path::new(&audio_path), Duration::from_secs(600)).unwrap();
        let cmp = VoiceComparer::new(&EMBEDDING.path_in(&models), 4).unwrap();
        for th in [0.7f32, 0.85] {
            let d = Diarizer::new(&SEGMENTATION.path_in(&models), &EMBEDDING.path_in(&models), Speakers::Auto, th, 4)
                .unwrap();
            let turns = d.diarize(&samples).unwrap();
            let turns = drop_noise_speakers(&turns);
            let voices = cmp.voices(&samples, &turns);
            println!("порог кластеризации {th}: говорящих {}", voices.len());
            for a in &voices {
                let row: Vec<String> = voices.iter().map(|b| format!("{:.2}", cosine(&a.embedding, &b.embedding))).collect();
                println!("  {} ({} с): {}", a.speaker, a.speech_ms / 1000, row.join(" "));
            }
            for sim in [0.4f32, 0.5, 0.6, 0.7] {
                let merged = merge_similar_speakers(&turns, &voices, sim);
                let mut ids: Vec<u32> = merged.iter().map(|t| t.speaker).collect();
                ids.sort_unstable();
                ids.dedup();
                println!("  сходство {sim}: говорящих {}", ids.len());
            }
        }
    }

    #[test]
    fn renumber_follows_first_appearance_and_moves_names() {
        let s = |speaker| Segment { start_ms: 0, end_ms: 1, text: "x".into(), speaker };
        let mut segs = vec![s(Some(2)), s(None), s(Some(0)), s(Some(2))];
        let (n, names) = renumber(&mut segs, &["Анна".into(), "".into(), "Борис".into()]);
        assert_eq!(n, 2);
        assert_eq!(segs.iter().map(|s| s.speaker).collect::<Vec<_>>(), vec![Some(0), None, Some(1), Some(0)]);
        assert_eq!(names, vec!["Борис", "Анна"]);
        let (n, names) = renumber(&mut [s(None)], &["Анна".into()]);
        assert_eq!((n, names.len()), (0, 0));
    }

    /// Повторное определение говорящих по готовой расшифровке (как `Service::rediarize`) и
    /// поиск по вопросу с выводом окружения для модели (N2, N3). Нужны `DIARIZE_TEST_MODELS`,
    /// `WHISPER_TEST_AUDIO`, `DIARIZE_TEST_TRANSCRIPT` (transcript.json записи) и
    /// `DIARIZE_TEST_QUESTION`. Запуск: `cargo test real_rediarize_and_ask -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_rediarize_and_ask() {
        use crate::audio;
        use std::time::Duration;

        let models = std::path::PathBuf::from(std::env::var("DIARIZE_TEST_MODELS").unwrap());
        let audio_path = std::env::var("WHISPER_TEST_AUDIO").unwrap();
        let raw = std::fs::read_to_string(std::env::var("DIARIZE_TEST_TRANSCRIPT").unwrap()).unwrap();
        let mut transcript: Transcript = serde_json::from_str(&raw).unwrap();
        let before = transcript.segments.iter().filter_map(|s| s.speaker).max().map_or(0, |m| m + 1);
        transcript.segments.iter_mut().for_each(|s| s.speaker = None);
        let ffmpeg = audio::locate_ffmpeg().unwrap();
        let samples = audio::decode(&ffmpeg, Path::new(&audio_path), Duration::from_secs(600)).unwrap();
        let on = DiarizeSettings { enabled: true, speakers: Speakers::Auto, threshold: DEFAULT_THRESHOLD };
        let found = label_speakers(on, &models, &samples, &mut transcript).unwrap();
        println!("говорящих было {before}, стало {found:?}");
        for s in transcript.segments.iter().take(30) {
            println!("  [{:>6.1}] {:?}: {}", s.start_ms as f32 / 1000.0, s.speaker, s.text);
        }
        let question = std::env::var("DIARIZE_TEST_QUESTION").unwrap();
        let index = crate::search::index::SearchIndex::new(transcript.segments.clone());
        let hits = index.search(&question, 5, None, &std::collections::HashMap::new());
        let messages = crate::llm::answer::build_messages(&question, &hits, &[]);
        println!("\n{}", messages[1].content);
    }

    #[test]
    fn similar_voices_are_merged_into_the_longer_one() {
        let v = |speaker, e: [f32; 2], speech_ms| Voice { speaker, embedding: normalize(e.to_vec()), speech_ms };
        // 0 и 2 почти одинаковы, 1 отличается.
        let voices = [v(0, [1.0, 0.05], 10_000), v(1, [0.0, 1.0], 50_000), v(2, [1.0, 0.0], 30_000)];
        let turns = [turn(0, 1000, 0), turn(1000, 2000, 1), turn(2000, 3000, 2)];
        let got: Vec<u32> = merge_similar_speakers(&turns, &voices, 0.6).iter().map(|t| t.speaker).collect();
        assert_eq!(got, vec![2, 1, 2]);
        // Высокий порог ничего не объединяет.
        let got: Vec<u32> = merge_similar_speakers(&turns, &voices, 0.9999).iter().map(|t| t.speaker).collect();
        assert_eq!(got, vec![0, 1, 2]);
        // Цепочка: объединённые голоса сходятся в одного.
        let chain = [v(0, [1.0, 0.0], 1000), v(1, [0.95, 0.3], 2000), v(2, [0.85, 0.5], 3000)];
        let got: Vec<u32> = merge_similar_speakers(&turns, &chain, 0.88).iter().map(|t| t.speaker).collect();
        assert!(got.iter().all(|&s| s == got[0]), "{got:?}");
        // Говорящие без отпечатка остаются как были.
        assert_eq!(merge_similar_speakers(&turns, &[], 0.1), turns.to_vec());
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
