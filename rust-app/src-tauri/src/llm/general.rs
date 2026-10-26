//! Общие вопросы («О чём запись?», «Какие решения приняли?»): ответ не лежит в одном
//! фрагменте, поэтому модели отдаётся вся расшифровка. Если она не помещается в контекст,
//! её читают по частям (выписывают нужное по вопросу), а ответ строят по выписке.

use std::collections::HashSet;

use super::answer::format_time;
use super::client::{ChatClient, ClientError, Message};
use crate::search::index::Hit;
use crate::transcribe::whisper::Segment;

/// Сколько знаков расшифровки отправлять модели за один запрос. Контекст сервера 16 384 токена.
/// Замер 2026-10-27 (Gemma 4, расшифровка вида «[м:сс] Говорящий N: текст»): 2,84 знака на токен,
/// то есть 40 тыс. знаков = 14,1 тыс. токенов, и с инструкцией и ответом запас всего около
/// тысячи токенов. 34 тыс. знаков (≈ 12 тыс. токенов) оставляют запас на худший случай
/// (2,5 знака на токен); если часть всё же не поместилась, она делится пополам (`read_part`).
/// Час речи — это 55–60 тыс. знаков, то есть две части; запись длиннее читается по частям.
pub const CHUNK_CHARS: usize = 34_000;

/// Токенов на итоговый ответ: пересказ длиннее, чем ответ на частный вопрос.
/// Замер на живой записи (PLAN L10): при 600 токенах длинный ответ обрывался на середине списка моментов.
const ANSWER_TOKENS: u32 = 900;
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
    Решения выноси в отдельный список «Решили:», не больше 8 пунктов; если прямых решений нет, \
    этот список не пиши. В списке «в записи обсуждалось» не больше 6 пунктов. \
    Время в этом тексте не указывай. \
    Потом с новой строки напиши «Основные моменты:» и не больше 6 строк вида «[м:сс] коротко, \
    что происходит», время бери из текста. \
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

/// Сервер отказал из-за того, что запрос не помещается в контекст модели.
fn is_context_overflow(e: &ClientError) -> bool {
    match e {
        ClientError::Http { status, body } if matches!(*status, 400 | 413 | 500) => {
            let b = body.to_lowercase();
            ["context", "exceed", "too large", "too long", "n_ctx", "n_keep"].iter().any(|m| b.contains(m))
        }
        _ => false,
    }
}

/// Сколько раз часть можно делить пополам, если она не помещается в контекст.
const MAX_SPLITS: usize = 3;

/// Читает одну часть записи и возвращает выписки из неё. Если сервер говорит, что часть
/// не помещается в контекст (токенов на знак вышло больше, чем рассчитано), делит её пополам.
fn read_part(
    client: &ChatClient,
    question: &str,
    part: usize,
    parts: usize,
    chunk: &str,
    cancelled: &dyn Fn() -> bool,
    splits: usize,
) -> Result<Vec<String>, ClientError> {
    match client.complete_cancellable(&notes_messages(question, part, parts, chunk), NOTES_TOKENS, cancelled) {
        Ok(note) => {
            let note = note.trim();
            if note.is_empty() || note.to_lowercase().trim_end_matches('.') == "нет" {
                Ok(Vec::new())
            } else {
                Ok(vec![note.to_string()])
            }
        }
        Err(e) if is_context_overflow(&e) && splits < MAX_SPLITS => {
            let lines: Vec<&str> = chunk.lines().collect();
            if lines.len() < 2 {
                return Err(e);
            }
            let (left, right) = lines.split_at(lines.len() / 2);
            let mut out = read_part(client, question, part, parts, &left.join("\n"), cancelled, splits + 1)?;
            out.extend(read_part(client, question, part, parts, &right.join("\n"), cancelled, splits + 1)?);
            Ok(out)
        }
        Err(e) => Err(e),
    }
}

/// Итоговый запрос. Если выписка не помещается в контекст, берётся её первая половина.
fn final_answer(
    client: &ChatClient,
    question: &str,
    text: &str,
    is_notes: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, ClientError> {
    let mut text = text.to_string();
    for _ in 0..=MAX_SPLITS {
        match client.complete_cancellable(&final_messages(question, &text, is_notes), ANSWER_TOKENS, cancelled) {
            Err(e) if is_context_overflow(&e) => {
                let keep = text.chars().count() / 2;
                if keep == 0 {
                    return Err(e);
                }
                text = text.chars().take(keep).collect();
            }
            other => return other,
        }
    }
    Err(ClientError::BadResponse("запись не помещается в контекст модели".into()))
}

/// Отвечает на общий вопрос по всей расшифровке. Длинную запись читает по частям;
/// `on_part(номер, всего)` сообщает, какую часть читают сейчас. Остановка (`cancelled`)
/// прерывает и ожидание ответа модели, а не только переход к следующей части.
pub fn answer_general(
    question: &str,
    segments: &[Segment],
    client: &ChatClient,
    cancelled: &dyn Fn() -> bool,
    on_part: &dyn Fn(usize, usize),
) -> Result<String, ClientError> {
    let mut lines = transcript_lines(segments);
    let mut is_notes = false;
    for _ in 0..MAX_ROUNDS {
        let chunks = chunk_lines(&lines, CHUNK_CHARS);
        if chunks.len() <= 1 {
            let text = chunks.into_iter().next().unwrap_or_default();
            return final_answer(client, question, &text, is_notes, cancelled);
        }
        let parts = chunks.len();
        let mut notes = Vec::new();
        for (i, chunk) in chunks.iter().enumerate() {
            if cancelled() {
                return Err(ClientError::Cancelled);
            }
            on_part(i + 1, parts);
            notes.extend(read_part(client, question, i + 1, parts, chunk, cancelled, 0)?);
        }
        if notes.is_empty() {
            return Ok(super::answer::NOT_FOUND.to_string());
        }
        lines = notes;
        is_notes = true;
    }
    // Выписка всё ещё длинная: отвечаем по её началу.
    let text: String = lines.join("\n").chars().take(CHUNK_CHARS).collect();
    final_answer(client, question, &text, true, cancelled)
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
        let a = answer_general("О чём запись?", &segs, &client(&url), &|| false, &|_, _| {}).unwrap();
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
        let a = answer_general("О чём запись?", &segs, &client(&url), &|| false, &|_, _| {}).unwrap();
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
        let r = answer_general("О чём запись?", &segs, &client(&url), &cancelled, &|_, _| {});
        assert!(matches!(r, Err(ClientError::Cancelled)));
        assert_eq!(count.load(Ordering::SeqCst), 1, "после остановки новых запросов нет");
    }

    /// Запись заданной длины: реплики по 8-9 с, около 120 знаков вместе с временем и говорящим
    /// (как в расшифровках whisper), примерно 55-60 тыс. знаков на час.
    fn meeting(hours: f64) -> Vec<Segment> {
        let total_ms = (hours * 3_600_000.0) as u64;
        let phrases = [
            "Давайте посмотрим, что у нас по срокам и кто за что отвечает на этой неделе.",
            "Тестировщикам нужно больше времени, поэтому релиз веб-версии лучше не торопить.",
            "По бюджету вопросов нет, закупку устройств для лаборатории согласуем отдельно.",
            "Мобильное приложение пока думаем, возможно выпустим позже, если исправим ошибки.",
        ];
        let mut out = Vec::new();
        let mut t = 0;
        let mut i = 0;
        while t < total_ms {
            let text = format!("{} Пункт {}.", phrases[i % phrases.len()], i % 97);
            out.push(seg(t, t + 8_000, &text, Some((i % 4) as u32)));
            t += 8_500;
            i += 1;
        }
        out
    }

    #[test]
    fn long_recordings_are_read_in_parts_that_fit_the_budget() {
        for hours in [1.0, 2.0, 3.0] {
            let segs = meeting(hours);
            let parts = chunk_lines(&transcript_lines(&segs), CHUNK_CHARS).len();
            let (url, count, sizes) = crate::llm::client::testserver::serve_sized(vec![Reply::ok_chat("[0:05] выписка")]);
            let seen = std::sync::Mutex::new(Vec::new());
            let on_part = |i: usize, n: usize| seen.lock().unwrap().push((i, n));
            let a = answer_general("О чём запись?", &segs, &client(&url), &|| false, &on_part).unwrap();
            assert!(a.contains("выписка"), "{hours} ч");
            assert!(parts >= (hours * 1.4) as usize, "{hours} ч: частей {parts}");
            // Каждая часть и один итоговый запрос; выписки короткие, второго круга нет.
            assert_eq!(count.load(Ordering::SeqCst), parts + 1, "{hours} ч");
            assert_eq!(*seen.lock().unwrap(), (1..=parts).map(|i| (i, parts)).collect::<Vec<_>>(), "{hours} ч: ход чтения");
            // Запрос не больше части плюс инструкция: Cyrillic в JSON занимает по 2 байта на знак.
            let biggest = *sizes.lock().unwrap().iter().max().unwrap();
            assert!(biggest <= CHUNK_CHARS * 2 + 4_000, "{hours} ч: запрос {biggest} байт");
        }
    }

    #[test]
    fn part_that_overflows_the_context_is_split_in_two() {
        let segs = meeting(2.0);
        let parts = chunk_lines(&transcript_lines(&segs), CHUNK_CHARS).len();
        let overflow = Reply::status("400 Bad Request", r#"{"error":{"message":"the request exceeds the available context size"}}"#);
        // Первая часть не помещается, остальные запросы проходят.
        let (url, count) = serve(vec![overflow, Reply::ok_chat("[0:05] выписка")]);
        let a = answer_general("О чём запись?", &segs, &client(&url), &|| false, &|_, _| {}).unwrap();
        assert!(a.contains("выписка"));
        // Отказ, две половины первой части, остальные части и итог.
        assert_eq!(count.load(Ordering::SeqCst), 1 + 2 + (parts - 1) + 1);
    }

    #[test]
    fn stopping_interrupts_a_long_request_without_waiting_for_the_model() {
        let segs = [seg(0, 5000, "Сегодня тепло.", None)];
        let (url, _) = serve(vec![Reply::ok_chat("поздний ответ").slow(Duration::from_secs(5))]);
        let started = std::time::Instant::now();
        let cancelled = || started.elapsed() > Duration::from_millis(300);
        let r = answer_general("О чём запись?", &segs, &client(&url), &cancelled, &|_, _| {});
        assert!(matches!(r, Err(ClientError::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(2), "остановка заняла {:?}", started.elapsed());
    }

    #[test]
    fn context_overflow_is_recognised_only_for_the_right_errors() {
        let e = |status, body: &str| ClientError::Http { status, body: body.into() };
        assert!(is_context_overflow(&e(400, "the request exceeds the available context size")));
        assert!(is_context_overflow(&e(500, "Prompt is too long for n_ctx")));
        assert!(!is_context_overflow(&e(503, "loading model")));
        assert!(!is_context_overflow(&e(400, "bad json")));
        assert!(!is_context_overflow(&ClientError::Network("x".into())));
    }

    /// Проверка на живой модели (PLAN L10): длинная расшифровка из `LLM_TEST_TRANSCRIPT` (JSON с
    /// сегментами) читается по частям через сервер из `LLM_TEST_URL`. Печатает ход, время и ответ.
    /// Запуск: `cargo test --lib real_long_recording -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_long_recording() {
        let url = std::env::var("LLM_TEST_URL").unwrap_or_else(|_| "http://127.0.0.1:8099".into());
        let path = std::env::var("LLM_TEST_TRANSCRIPT").expect("LLM_TEST_TRANSCRIPT");
        let transcript: crate::transcribe::whisper::Transcript = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let question = std::env::var("LLM_TEST_QUESTION").unwrap_or_else(|_| "Какие решения приняли на встрече?".into());
        let chars: usize = transcript_lines(&transcript.segments).iter().map(|l| l.chars().count() + 1).sum();
        let client = ChatClient::new(&url, crate::llm::client::READING_TIMEOUT, crate::llm::client::READING_RETRIES);
        let started = std::time::Instant::now();
        let on_part = |i: usize, n: usize| println!("[{:>5.0} с] часть {i} из {n}", started.elapsed().as_secs_f64());
        let answer = answer_general(&question, &transcript.segments, &client, &|| false, &on_part).expect("ответ модели");
        println!("всего {chars} знаков, {:.0} с", started.elapsed().as_secs_f64());
        println!("--- ответ модели ---
{answer}");
        let (text, hits) = parse_answer(&answer, &transcript.segments);
        println!("--- после проверки решений ---
{text}");
        for h in &hits {
            println!("  [{}] {}", crate::llm::answer::format_time(h.start_ms), h.text);
        }
    }

    #[test]
    fn nothing_found_in_any_part_means_not_found() {
        let text = "слово ".repeat(400);
        let segs: Vec<Segment> = (0..30).map(|i| seg(i * 10_000, i * 10_000 + 9000, &text, None)).collect();
        let (url, count) = serve(vec![Reply::ok_chat("нет")]);
        let a = answer_general("Кто купил машину?", &segs, &client(&url), &|| false, &|_, _| {}).unwrap();
        assert_eq!(a, crate::llm::answer::NOT_FOUND);
        let parts = chunk_lines(&transcript_lines(&segs), CHUNK_CHARS).len();
        assert_eq!(count.load(Ordering::SeqCst), parts);
    }

    #[test]
    fn model_failure_is_an_error() {
        let (url, _) = serve(vec![Reply::status("500 Internal Server Error", "сбой")]);
        let r = answer_general("О чём?", &[seg(0, 1000, "Привет.", None)], &client(&url), &|| false, &|_, _| {});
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
