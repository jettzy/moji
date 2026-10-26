//! Экспорт расшифровки: текст по предложениям (`.txt`) и субтитры (`.srt`).

use crate::llm::answer::format_time;
use crate::transcribe::whisper::{Segment, Transcript};

/// Предложение не склеивается дольше этого по времени и по длине, чтобы не получить стену текста.
/// Те же пределы, что в `src/sentences.js`.
const MAX_MS: u64 = 30_000;
const MAX_CHARS: usize = 450;

/// Формат экспорта.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Txt,
    Srt,
}

impl Format {
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "txt" => Some(Self::Txt),
            "srt" => Some(Self::Srt),
            _ => None,
        }
    }
}

/// Убирает ведущее тире реплики («- Да») и лишние пробелы.
fn clean(text: &str) -> String {
    let trimmed = text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '–' | '—'));
    trimmed.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn ends_sentence(text: &str) -> bool {
    let t = text.trim_end_matches(['"', '»', '”', '\'', ')', ']']);
    t.ends_with(['.', '!', '?', '…'])
}

/// Склеивает сегменты whisper в целые предложения. Новая группа начинается
/// с нового говорящего и после конца предложения.
pub fn group_sentences(segments: &[Segment]) -> Vec<Segment> {
    let mut groups: Vec<Segment> = Vec::new();
    for seg in segments {
        let text = clean(&seg.text);
        if text.is_empty() {
            continue;
        }
        if let Some(cur) = groups.last_mut() {
            let can_join = cur.speaker == seg.speaker
                && !ends_sentence(&cur.text)
                && seg.end_ms.saturating_sub(cur.start_ms) <= MAX_MS
                && cur.text.chars().count() + text.chars().count() < MAX_CHARS;
            if can_join {
                cur.text.push(' ');
                cur.text.push_str(&text);
                cur.end_ms = seg.end_ms;
                continue;
            }
        }
        groups.push(Segment { text, ..seg.clone() });
    }
    groups
}

/// Подпись говорящего: своё имя или «Говорящий N». `names[i]` — имя говорящего с номером `i`.
pub fn speaker_label(speaker: u32, names: &[String]) -> String {
    match names.get(speaker as usize).map(|n| n.trim()) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => format!("Говорящий {}", speaker + 1),
    }
}

/// Текст: «[м:сс] Говорящий N: предложение».
pub fn to_txt(title: &str, t: &Transcript, names: &[String]) -> String {
    let mut out = format!("{title}\n\n");
    for seg in group_sentences(&t.segments) {
        out.push_str(&format!("[{}] ", format_time(seg.start_ms)));
        if let Some(s) = seg.speaker {
            out.push_str(&format!("{}: ", speaker_label(s, names)));
        }
        out.push_str(&seg.text);
        out.push('\n');
    }
    out
}

/// Время субтитров: «чч:мм:сс,ммм».
fn srt_time(ms: u64) -> String {
    format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Субтитры по сегментам whisper (они короче предложений и подходят для экрана).
/// Смена говорящего отмечается в начале реплики.
pub fn to_srt(t: &Transcript, names: &[String]) -> String {
    let mut out = String::new();
    let mut n = 0;
    let mut prev_speaker = None;
    for seg in &t.segments {
        let text = clean(&seg.text);
        if text.is_empty() {
            continue;
        }
        n += 1;
        let label = match seg.speaker {
            Some(s) if prev_speaker != Some(s) => format!("{}: ", speaker_label(s, names)),
            _ => String::new(),
        };
        prev_speaker = seg.speaker;
        // Конец не раньше начала: иначе плееры отбрасывают строку.
        let end = seg.end_ms.max(seg.start_ms + 1);
        out.push_str(&format!("{n}\n{} --> {}\n{label}{text}\n\n", srt_time(seg.start_ms), srt_time(end)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start_ms: u64, end_ms: u64, text: &str, speaker: Option<u32>) -> Segment {
        Segment { start_ms, end_ms, text: text.into(), speaker }
    }

    fn transcript(segments: Vec<Segment>) -> Transcript {
        Transcript { language: Some("ru".into()), segments }
    }

    #[test]
    fn sentences_join_until_end_and_split_on_speaker() {
        let t = transcript(vec![
            seg(0, 2_000, " - Мы решили", Some(0)),
            seg(2_000, 4_000, "перенести срок.", Some(0)),
            seg(4_000, 5_000, "Хорошо.", Some(1)),
            seg(5_000, 6_000, "   ", Some(1)),
        ]);
        let g = group_sentences(&t.segments);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].start_ms, g[0].end_ms), (0, 4_000));
        assert_eq!(g[0].text, "Мы решили перенести срок.");
        assert_eq!(g[1].speaker, Some(1));
    }

    #[test]
    fn long_sentence_is_not_joined_forever() {
        let t = transcript(vec![seg(0, 20_000, "а", None), seg(20_000, 40_000, "б", None)]);
        assert_eq!(group_sentences(&t.segments).len(), 2);
    }

    #[test]
    fn txt_uses_names_and_falls_back_to_numbers() {
        let t = transcript(vec![seg(0, 1_000, "Привет.", Some(0)), seg(1_000, 2_000, "Да.", Some(1))]);
        let txt = to_txt("a", &t, &["Анна".into(), " ".into()]);
        assert_eq!(txt, "a\n\n[0:00] Анна: Привет.\n[0:01] Говорящий 2: Да.\n");
    }

    #[test]
    fn srt_has_numbered_cues_and_marks_speaker_changes() {
        let t = transcript(vec![
            seg(0, 1_500, "Привет", Some(0)),
            seg(1_500, 3_661_250, "как дела", Some(0)),
            seg(3_661_250, 3_661_250, "Нормально", Some(1)),
        ]);
        let srt = to_srt(&t, &[]);
        assert_eq!(
            srt,
            "1\n00:00:00,000 --> 00:00:01,500\nГоворящий 1: Привет\n\n\
             2\n00:00:01,500 --> 01:01:01,250\nкак дела\n\n\
             3\n01:01:01,250 --> 01:01:01,251\nГоворящий 2: Нормально\n\n"
        );
    }

    #[test]
    fn format_is_parsed_case_insensitively() {
        assert_eq!(Format::parse("SRT"), Some(Format::Srt));
        assert_eq!(Format::parse("doc"), None);
    }
}
