//! Общие вопросы («О чём запись?», «Какие решения приняли?»): ответ не лежит в одном
//! фрагменте, поэтому модели отдаётся вся расшифровка. Если она не помещается в контекст,
//! её читают по частям (выписывают нужное по вопросу), а ответ строят по выписке.

use std::collections::HashSet;

use super::answer::format_time;
use super::client::{ChatClient, ClientError, Message};
use crate::search::index::Hit;
use crate::transcribe::whisper::Segment;

/// Сколько знаков расшифровки отправлять модели за один запрос. Контекст сервера 16 384 токена;
/// живая русская речь даёт около 3 знаков на токен, около 2000 токенов уходит на инструкцию и
/// ответ. 40 тыс. знаков (≈ 13 тыс. токенов) — это час речи; запись длиннее читается по частям.
pub const CHUNK_CHARS: usize = 40_000;

/// Токенов на итоговый ответ: пересказ длиннее, чем ответ на частный вопрос.
const ANSWER_TOKENS: u32 = 600;
/// Токенов на выписку из одной части.
const NOTES_TOKENS: u32 = 450;
/// Сколько раз выписку можно сжимать, прежде чем отвечать по тому, что есть.
const MAX_ROUNDS: usize = 4;
/// Сколько отрезков показать под ответом.
const MAX_CITED: usize = 6;

/// Слова и обороты, по которым вопрос считается общим: ответ нужно собирать по всей записи.
const MARKERS: &[&str] = &[
    "о чем", "о чём", "про что", "суть", "тема", "темы", "кратко", "краткое", "коротко", "резюме",
    "итог", "итоги", "основн", "главн", "перескаж", "пересказ", "расскаж", "содержани",
    "обсуждал", "обсуждени", "решени", "договорил", "перечисли", "какие вопросы", "что было",
    "что произошло", "кто участв", "сколько говорящ", "сколько человек", "участник", "выводы",
    "вывод", "задачи", "поручени", "следующие шаги", "план",
];

/// Вопрос про запись целиком, а не про конкретную фразу.
pub fn is_general(question: &str) -> bool {
    let q = question.to_lowercase();
    MARKERS.iter().any(|m| q.contains(m))
}

/// Строки расшифровки: «[м:сс] Говорящий N: текст».
pub fn transcript_lines(segments: &[Segment]) -> Vec<String> {
    segments
        .iter()
        .map(|s| match s.speaker {
            Some(n) => format!("[{}] Говорящий {}: {}", format_time(s.start_ms), n + 1, s.text),
            None => format!("[{}] {}", format_time(s.start_ms), s.text),
        })
        .collect()
}

/// Делит строки на части не длиннее `limit` знаков; строка не разрезается.
pub fn chunk_lines(lines: &[String], limit: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut cur = String::new();
    for line in lines {
        if !cur.is_empty() && cur.chars().count() + line.chars().count() + 1 > limit {
            chunks.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        cur.push_str(line);
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

const SYSTEM: &str = "Ты помощник, который отвечает на вопросы по расшифровке записи. \
    Отвечай по-русски, только по приведённому тексту, ничего не выдумывай: не добавляй сроки, \
    суммы, имена и исполнителей, которых нет в тексте. \
    Сначала напиши ответ текстом: на общий вопрос («о чём запись», «что обсуждали») это \
    пересказ — одна фраза о теме и список пунктов «в записи обсуждалось…». \
    Пиши «решили» или «договорились» только там, где участники прямо согласились или \
    подвели итог. Если вариант только обсуждали, предлагали или сомневались, пиши \
    «обсуждали», «предложили», «пока не решено». Если неясно, напиши «из записи не ясно». \
    Решения выноси в отдельный список «Решили:»; если прямых решений нет, этот список не пиши. \
    Время в этом тексте не указывай. \
    Потом с новой строки напиши «Основные моменты:» и 3–6 строк вида «[м:сс] коротко, что \
    происходит», время бери из текста. \
    Если ответа в тексте нет, так и скажи и блок моментов не пиши.";

fn final_messages(question: &str, text: &str, is_notes: bool) -> Vec<Message> {
    let label = if is_notes { "Выписка из записи по частям" } else { "Расшифровка записи" };
    vec![Message::system(SYSTEM), Message::user(format!("{label}:\n{text}\n\nВопрос: {question}"))]
}

fn notes_messages(question: &str, part: usize, parts: usize, text: &str) -> Vec<Message> {
    vec![
        Message::system(
            "Ты читаешь часть длинной расшифровки записи и делаешь выписку для ответа на вопрос. \
             Выпиши по-русски кратко, до 8 пунктов, только то, что нужно для ответа на вопрос \
             (факты, решения, имена, цифры). Перед каждым пунктом оставляй время из текста в \
             квадратных скобках, например [1:05]. Ничего не выдумывай. Решением считай только то, \
             с чем участники прямо согласились; предложения и обсуждения решениями не называй. \
             Если в части нет ничего нужного, напиши: нет.",
        ),
        Message::user(format!("Часть {part} из {parts}:\n{text}\n\nВопрос: {question}")),
    ]
}

/// Отвечает на общий вопрос по всей расшифровке. Длинную запись читает по частям.
pub fn answer_general(
    question: &str,
    segments: &[Segment],
    client: &ChatClient,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, ClientError> {
    let mut lines = transcript_lines(segments);
    let mut is_notes = false;
    for _ in 0..MAX_ROUNDS {
        let chunks = chunk_lines(&lines, CHUNK_CHARS);
        if chunks.len() <= 1 {
            let text = chunks.into_iter().next().unwrap_or_default();
            return client.complete(&final_messages(question, &text, is_notes), ANSWER_TOKENS);
        }
        let parts = chunks.len();
        let mut notes = Vec::new();
        for (i, chunk) in chunks.iter().enumerate() {
            if cancelled() {
                return Err(ClientError::Cancelled);
            }
            let note = client.complete(&notes_messages(question, i + 1, parts, chunk), NOTES_TOKENS)?;
            let note = note.trim();
            if !note.is_empty() && note.to_lowercase().trim_end_matches('.') != "нет" {
                notes.push(note.to_string());
            }
        }
        if notes.is_empty() {
            return Ok(super::answer::NOT_FOUND.to_string());
        }
        lines = notes;
        is_notes = true;
    }
    // Выписка всё ещё длинная: отвечаем по её началу.
    let text: String = lines.join("\n").chars().take(CHUNK_CHARS).collect();
    client.complete(&final_messages(question, &text, true), ANSWER_TOKENS)
}

/// Моменты времени «м:сс» или «ч:мм:сс» из текста ответа, в миллисекундах.
pub fn cited_times(text: &str) -> Vec<u64> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !chars[i].is_ascii_digit() || (i > 0 && (chars[i - 1].is_ascii_digit() || chars[i - 1] == ':')) {
            i += 1;
            continue;
        }
        let mut parts: Vec<u64> = Vec::new();
        let mut j = i;
        loop {
            let start = j;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            let digits: String = chars[start..j].iter().collect();
            let ok = !digits.is_empty() && (parts.is_empty() && digits.len() <= 2 || digits.len() == 2);
            if !ok {
                parts.clear();
                break;
            }
            parts.push(digits.parse().unwrap_or(0));
            if parts.len() < 3 && j + 1 < chars.len() && chars[j] == ':' && chars[j + 1].is_ascii_digit() {
                j += 1;
            } else {
                break;
            }
        }
        i = j.max(i + 1);
        let sec = match parts.as_slice() {
            [m, s] if *s < 60 => m * 60 + s,
            [h, m, s] if *m < 60 && *s < 60 => h * 3600 + m * 60 + s,
            _ => continue,
        };
        out.push(sec * 1000);
    }
    out
}

/// Делит ответ модели на текст и «Основные моменты» (время и краткое описание).
/// Без блока моментов весь ответ остаётся текстом.
pub fn split_moments(answer: &str) -> (String, Vec<(u64, String)>) {
    let clean = |l: &str| l.trim().trim_start_matches(['#', '*', ' ']).trim_end_matches(['*', ' ']).to_lowercase();
    let lines: Vec<&str> = answer.lines().collect();
    let Some(at) = lines.iter().position(|l| {
        let c = clean(l);
        c.starts_with("основные моменты") || c.starts_with("ключевые моменты")
    }) else {
        return (answer.trim().to_string(), Vec::new());
    };
    let body = lines[..at].join("\n").trim().to_string();
    let mut moments = Vec::new();
    for line in &lines[at + 1..] {
        let Some(&ms) = cited_times(line).first() else { continue };
        // Описание: строка без времени в скобках и без маркеров списка и тире в начале.
        let desc = match (line.find('['), line.find(']')) {
            (Some(i), Some(j)) if j > i => format!("{}{}", &line[..i], &line[j + 1..]),
            _ => line.to_string(),
        };
        let desc = desc.trim().trim_start_matches(['-', '*', '•', '–', '—', ' ', ':']).trim().to_string();
        if !desc.is_empty() {
            moments.push((ms, desc));
        }
    }
    (body, moments)
}

/// Текст и отрезки для ответа на общий вопрос: описания моментов привязываются к фразам записи.
///
/// Пункты о решениях проверяются по тексту записи (`decisions::verify_decisions`):
/// непроверенные убираются, проверенные становятся отрезками под ответом.
pub fn parse_answer(answer: &str, segments: &[Segment]) -> (String, Vec<Hit>) {
    let (body, moments) = split_moments(answer);
    let (body, decision_hits) = super::decisions::verify_decisions(&body, segments);
    // Фразы, уже занятые подтверждёнными решениями, второй раз не показываем.
    let mut seen: HashSet<usize> = decision_hits
        .iter()
        .filter_map(|h| segments.iter().position(|s| s.start_ms == h.start_ms))
        .collect();
    let mut hits = decision_hits;
    for (t, desc) in moments {
        let found = segments
            .iter()
            .position(|s| t >= s.start_ms && t < s.end_ms.max(s.start_ms + 1))
            .or_else(|| segments.iter().rposition(|s| s.start_ms <= t));
        let Some(i) = found else { continue };
        if !seen.insert(i) {
            continue;
        }
        let s = &segments[i];
        hits.push(Hit { start_ms: s.start_ms, end_ms: s.end_ms, text: desc, score: 1.0, speaker: s.speaker });
        if hits.len() == MAX_CITED {
            break;
        }
    }
    if hits.is_empty() {
        hits = cited_hits(&body, segments);
    }
    (body, hits)
}

/// Отрезки расшифровки, на которые ссылается ответ (по указанным в нём моментам времени).
pub fn cited_hits(text: &str, segments: &[Segment]) -> Vec<Hit> {
    let mut seen = HashSet::new();
    let mut hits = Vec::new();
    for t in cited_times(text) {
        let found = segments
            .iter()
            .position(|s| t >= s.start_ms && t < s.end_ms.max(s.start_ms + 1))
            .or_else(|| segments.iter().rposition(|s| s.start_ms <= t));
        let Some(i) = found else { continue };
        if !seen.insert(i) {
            continue;
        }
        let s = &segments[i];
        hits.push(Hit { start_ms: s.start_ms, end_ms: s.end_ms, text: s.text.clone(), score: 1.0, speaker: s.speaker });
        if hits.len() == MAX_CITED {
            break;
        }
    }
    hits
}

/// Без модели: общий вопрос не решить, поэтому показываем начало записи, равномерно по времени.
pub fn outline(segments: &[Segment]) -> (String, Vec<Hit>) {
    const POINTS: usize = 5;
    if segments.is_empty() {
        return (super::answer::NOT_FOUND.to_string(), Vec::new());
    }
    let step = (segments.len() as f64 / POINTS as f64).max(1.0);
    let mut picked = Vec::new();
    let mut pos = 0.0;
    while (pos as usize) < segments.len() && picked.len() < POINTS {
        picked.push(pos as usize);
        pos += step;
    }
    let hits: Vec<Hit> = picked
        .iter()
        .map(|&i| {
            let s = &segments[i];
            Hit { start_ms: s.start_ms, end_ms: s.end_ms, text: s.text.clone(), score: 1.0, speaker: s.speaker }
        })
        .collect();
    let text = hits
        .iter()
        .map(|h| format!("[{}] {}", format_time(h.start_ms), h.text))
        .collect::<Vec<_>>()
        .join("\n");
    (text, hits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::client::testserver::{Reply, serve};
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    fn seg(start_ms: u64, end_ms: u64, text: &str, speaker: Option<u32>) -> Segment {
        Segment { start_ms, end_ms, text: text.into(), speaker }
    }

    fn client(url: &str) -> ChatClient {
        ChatClient::with_backoff(url, Duration::from_secs(2), 0, Duration::from_millis(10))
    }

    #[test]
    fn general_questions_are_recognised() {
        for q in [
            "О чём говорят в этой записи?",
            "О чем запись",
            "Какие решения приняли?",
            "Перескажи кратко",
            "Сколько говорящих?",
            "Какие были итоги встречи",
        ] {
            assert!(is_general(q), "{q}");
        }
        for q in ["Что говорят про виски?", "Сколько стоит ремонт?", "Кто сказал про бюджет"] {
            assert!(!is_general(q), "{q}");
        }
    }

    #[test]
    fn lines_have_time_and_speaker() {
        let lines = transcript_lines(&[seg(65_000, 70_000, "Привет.", Some(1)), seg(0, 1000, "Да.", None)]);
        assert_eq!(lines, vec!["[1:05] Говорящий 2: Привет.", "[0:00] Да."]);
    }

    #[test]
    fn chunks_respect_limit_and_keep_lines_whole() {
        let lines: Vec<String> = (0..10).map(|i| format!("строка номер {i}")).collect();
        let chunks = chunk_lines(&lines, 40);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|c| c.chars().count() <= 40));
        assert_eq!(chunks.join("\n"), lines.join("\n"));
        assert!(chunk_lines(&[], 40).is_empty());
        // Одна строка длиннее предела остаётся целой.
        assert_eq!(chunk_lines(&["очень длинная строка".to_string()], 5).len(), 1);
    }

    #[test]
    fn times_are_found_in_answers() {
        assert_eq!(cited_times("Решили [0:07] и позже (1:05–1:20), в [1:02:03] итог"), vec![7000, 65_000, 80_000, 3_723_000]);
        // Не время: дроби, версии, большие числа, секунды больше 59.
        assert!(cited_times("версия 3.5, 12345, 2:75, 10:5, 100 рублей").is_empty());
    }

    #[test]
    fn cited_hits_map_times_to_segments_without_repeats() {
        let segs = [seg(0, 5000, "Первая.", None), seg(5000, 12_000, "Вторая.", Some(0)), seg(12_000, 20_000, "Третья.", None)];
        let hits = cited_hits("[0:06] и ещё [0:08], затем [0:15] и [9:59]", &segs);
        let starts: Vec<u64> = hits.iter().map(|h| h.start_ms).collect();
        assert_eq!(starts, vec![5000, 12_000]);
        assert_eq!(hits[0].speaker, Some(0));
        assert!(cited_hits("без времени", &segs).is_empty());
    }

    #[test]
    fn answer_is_split_into_text_and_moments() {
        let segs = [seg(0, 5000, "Первая.", None), seg(5000, 12_000, "Решили выпустить релиз в четверг.", Some(1)), seg(65_000, 70_000, "Третья.", None)];
        let raw = "В записи обсуждались сроки.
* решили выпустить в четверг

**Основные моменты:**
- [0:06] Обсуждают сроки
* [1:06] — Решение по бюджету
строка без времени";
        let (text, hits) = parse_answer(raw, &segs);
        assert_eq!(text, "В записи обсуждались сроки.
• решили выпустить в четверг");
        // Подтверждённое решение показано первым, та же фраза среди моментов не повторяется.
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].start_ms, hits[0].text.as_str(), hits[0].speaker), (5000, "решили выпустить в четверг", Some(1)));
        assert_eq!((hits[1].start_ms, hits[1].text.as_str()), (65_000, "Решение по бюджету"));
    }

    #[test]
    fn invented_decision_is_removed_from_the_general_answer() {
        let segs = [seg(0, 5000, "Обсуждаем релиз, возможно выпустим в четверг.", None), seg(5000, 12_000, "Пока не уверены, надо ещё проверить.", None)];
        let raw = "В записи обсуждали релиз.

Решили:
- выпустить релиз в четверг и уволить тестировщика

Основные моменты:
- [0:00] Обсуждение релиза";
        let (text, hits) = parse_answer(raw, &segs);
        assert!(text.contains("не нашлось прямых решений"), "{text}");
        assert!(!text.contains("уволить"), "{text}");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].text, "Обсуждение релиза");
    }

    #[test]
    fn answer_without_moments_block_stays_text_and_uses_cited_times() {
        let segs = [seg(0, 5000, "Первая.", None), seg(5000, 12_000, "Вторая.", None)];
        let (text, hits) = parse_answer("Говорят о сроках [0:06].", &segs);
        assert_eq!(text, "Говорят о сроках [0:06].");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].text, "Вторая.");
    }

    #[test]
    fn short_transcript_goes_to_the_model_in_one_request() {
        let (url, count) = serve(vec![Reply::ok_chat("Говорят о погоде [0:00].")]);
        let segs = [seg(0, 5000, "Сегодня тепло.", None)];
        let a = answer_general("О чём запись?", &segs, &client(&url), &|| false).unwrap();
        assert_eq!(a, "Говорят о погоде [0:00].");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn long_transcript_is_read_in_parts_then_answered() {
        let text = "слово ".repeat(400);
        let segs: Vec<Segment> = (0..30).map(|i| seg(i * 10_000, i * 10_000 + 9000, &text, None)).collect();
        let parts = chunk_lines(&transcript_lines(&segs), CHUNK_CHARS).len();
        assert!(parts > 1);
        let (url, count) = serve(vec![Reply::ok_chat("[0:00] выписка"), Reply::ok_chat("[0:00] выписка")]);
        let a = answer_general("О чём запись?", &segs, &client(&url), &|| false).unwrap();
        assert!(a.contains("выписка"));
        // Каждая часть и один итоговый запрос.
        assert_eq!(count.load(Ordering::SeqCst), parts + 1);
    }

    #[test]
    fn stopping_between_parts_cancels_without_further_requests() {
        let text = "слово ".repeat(400);
        let segs: Vec<Segment> = (0..30).map(|i| seg(i * 10_000, i * 10_000 + 9000, &text, None)).collect();
        let (url, count) = serve(vec![Reply::ok_chat("[0:00] выписка")]);
        // Первая часть читается, перед второй пользователь нажимает «Остановить».
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let cancelled = || calls.fetch_add(1, Ordering::SeqCst) >= 1;
        let r = answer_general("О чём запись?", &segs, &client(&url), &cancelled);
        assert!(matches!(r, Err(ClientError::Cancelled)));
        assert_eq!(count.load(Ordering::SeqCst), 1, "после остановки новых запросов нет");
    }

    #[test]
    fn nothing_found_in_any_part_means_not_found() {
        let text = "слово ".repeat(400);
        let segs: Vec<Segment> = (0..30).map(|i| seg(i * 10_000, i * 10_000 + 9000, &text, None)).collect();
        let (url, count) = serve(vec![Reply::ok_chat("нет")]);
        let a = answer_general("Кто купил машину?", &segs, &client(&url), &|| false).unwrap();
        assert_eq!(a, crate::llm::answer::NOT_FOUND);
        let parts = chunk_lines(&transcript_lines(&segs), CHUNK_CHARS).len();
        assert_eq!(count.load(Ordering::SeqCst), parts);
    }

    #[test]
    fn model_failure_is_an_error() {
        let (url, _) = serve(vec![Reply::status("500 Internal Server Error", "сбой")]);
        let r = answer_general("О чём?", &[seg(0, 1000, "Привет.", None)], &client(&url), &|| false);
        assert!(r.is_err());
    }

    #[test]
    fn outline_picks_spread_out_segments() {
        let segs: Vec<Segment> = (0..20).map(|i| seg(i * 1000, i * 1000 + 900, &format!("фраза {i}"), None)).collect();
        let (text, hits) = outline(&segs);
        assert_eq!(hits.len(), 5);
        assert_eq!(hits[0].start_ms, 0);
        assert!(hits[4].start_ms >= 12_000);
        assert!(text.starts_with("[0:00] фраза 0"));
        assert_eq!(outline(&[]).1.len(), 0);
    }
}
