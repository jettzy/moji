//! Ответ на вопрос по найденным отрезкам: через языковую модель или, если её нет
//! или она не ответила, из самих найденных фраз (`extractive_answer`).

use std::collections::HashSet;

use super::client::{ChatClient, ClientError, Message};
use crate::export::speaker_label;
use crate::search::bm25::tokenize;
use crate::search::index::Hit;

/// Сколько токенов отвести на ответ модели (1–3 предложения).
const MAX_ANSWER_TOKENS: u32 = 300;

/// Фраза, когда в записи ничего не нашлось.
pub const NOT_FOUND: &str = "В записи не нашлось ответа на этот вопрос.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Ответ написала языковая модель.
    Llm,
    /// Ответ собран из найденных фраз.
    Extractive,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Answer {
    pub text: String,
    pub source: Source,
    /// Почему не использована модель, если она была, но не ответила.
    pub llm_error: Option<String>,
}

/// «м:сс» или «ч:мм:сс».
pub fn format_time(ms: u64) -> String {
    let sec = ms / 1000;
    let (h, m, s) = (sec / 3600, sec % 3600 / 60, sec % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Строка фрагмента: «[м:сс] Имя: текст» или «[м:сс] текст» без говорящего.
fn line(start_ms: u64, speaker: Option<u32>, text: &str, names: &[String]) -> String {
    match speaker {
        Some(s) => format!("[{}] {}: {}", format_time(start_ms), speaker_label(s, names), text),
        None => format!("[{}] {}", format_time(start_ms), text),
    }
}

/// Сообщения для модели: фрагменты расшифровки с метками времени и вопрос. Фрагмент с
/// окружением (`Hit::context`) идёт репликами: так модель видит и вопрос, и ответ на него.
/// `names` — имена говорящих, заданные пользователем.
pub fn build_messages(question: &str, hits: &[Hit], names: &[String]) -> Vec<Message> {
    let context = hits
        .iter()
        .map(|h| {
            if h.context.is_empty() {
                line(h.start_ms, h.speaker, &h.text, names)
            } else {
                h.context.iter().map(|l| line(l.start_ms, l.speaker, &l.text, names)).collect::<Vec<_>>().join("\n")
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n");
    vec![
        Message::system(
            "Ты помощник, который отвечает на вопросы по расшифровке записи. \
             Отвечай по-русски, коротко (1–3 предложения), только по приведённым фрагментам. \
             Если в фрагменте звучит вопрос, ответом обычно служат следующие за ним реплики собеседника. \
             Расшифровка сделана автоматически: названия, имена и термины в ней и в вопросе могут быть \
             записаны по-разному (латиницей и кириллицей, на слух, с ошибками) или названы иначе. \
             Если фрагменты отвечают на вопрос хотя бы частично, ответь по ним и коротко оговори, как понял название. \
             Говори, что ответа нет, только если фрагменты вообще не о том.",
        ),
        Message::user(format!("Фрагменты:\n{context}\n\nВопрос: {question}")),
    ]
}

/// Делит текст на предложения по `.`, `!`, `?`, `…` перед пробелом.
fn split_sentences(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if matches!(c, '.' | '!' | '?' | '…') && chars.peek().is_some_and(|&(_, n)| n.is_whitespace()) {
            out.push(&text[start..i + c.len_utf8()]);
            start = i + c.len_utf8();
        }
    }
    out.push(&text[start..]);
    out.into_iter().map(str::trim).filter(|s| !s.is_empty()).collect()
}

/// Без языковой модели: из двух лучших отрезков берём до двух предложений с наибольшим
/// числом слов вопроса (при равенстве выигрывает более ранний отрезок и более раннее
/// предложение) и выдаём их в порядке записи. Если слов вопроса нигде нет, берётся
/// первое предложение лучшего отрезка.
pub fn extractive_answer(question: &str, hits: &[Hit]) -> String {
    let q: HashSet<String> = tokenize(question).into_iter().collect();
    // (совпадения, отрезок, позиция, предложение)
    let mut cands: Vec<(usize, usize, usize, &str)> = Vec::new();
    for (rank, hit) in hits.iter().take(2).enumerate() {
        for (pos, sent) in split_sentences(&hit.text).into_iter().enumerate() {
            let matches = tokenize(sent).iter().filter(|t| q.contains(*t)).count();
            cands.push((matches, rank, pos, sent));
        }
    }
    if cands.is_empty() {
        return String::new();
    }
    cands.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut top: Vec<_> = cands.iter().take(2).filter(|c| c.0 > 0).cloned().collect();
    if top.is_empty() {
        top.push(cands[0]);
    }
    top.sort_by_key(|c| (c.1, c.2));
    top.iter().map(|c| c.3).collect::<Vec<_>>().join(" ")
}

/// Отвечает на вопрос. С `client` сначала спрашивает модель; если она недоступна или
/// вернула ошибку, ответ собирается из найденных фраз, а причина попадает в `llm_error`.
pub fn answer(question: &str, hits: &[Hit], client: Option<&ChatClient>, names: &[String]) -> Answer {
    if hits.is_empty() {
        return Answer { text: NOT_FOUND.to_string(), source: Source::Extractive, llm_error: None };
    }
    let mut llm_error = None;
    if let Some(client) = client {
        match client.complete(&build_messages(question, hits, names), MAX_ANSWER_TOKENS) {
            Ok(text) if !text.is_empty() => {
                return Answer { text, source: Source::Llm, llm_error: None };
            }
            Ok(_) => llm_error = Some("языковая модель вернула пустой ответ".to_string()),
            Err(e) => llm_error = Some(describe(&e)),
        }
    }
    Answer { text: extractive_answer(question, hits), source: Source::Extractive, llm_error }
}

fn describe(e: &ClientError) -> String {
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::client::testserver::{Reply, serve};
    use std::time::Duration;

    fn hit(start_ms: u64, text: &str, speaker: Option<u32>) -> Hit {
        Hit { start_ms, end_ms: start_ms + 10_000, text: text.into(), score: 1.0, speaker, context: Vec::new() }
    }

    #[test]
    fn context_is_sent_line_by_line_with_names() {
        use crate::search::index::Line;
        let mut h = hit(4_000, "какие преимущества дает эта связка", Some(0));
        h.context = vec![
            Line { start_ms: 4_000, speaker: Some(0), text: "какие преимущества дает эта связка".into() },
            Line { start_ms: 35_000, speaker: Some(1), text: "единое окно поддержки".into() },
        ];
        let m = build_messages("преимущества?", &[h], &["Никита".into()]);
        assert!(m[1].content.contains("[0:04] Никита: какие преимущества дает эта связка\n[0:35] Говорящий 2: единое окно поддержки"), "{}", m[1].content);
    }

    fn client(url: &str) -> ChatClient {
        ChatClient::with_backoff(url, Duration::from_millis(400), 1, Duration::from_millis(10))
    }

    #[test]
    fn time_is_formatted_with_and_without_hours() {
        assert_eq!(format_time(0), "0:00");
        assert_eq!(format_time(65_000), "1:05");
        assert_eq!(format_time(3_725_000), "1:02:05");
    }

    #[test]
    fn prompt_contains_fragments_times_speakers_and_question() {
        let m = build_messages("Сколько стоит?", &[hit(65_000, "Это стоит сто рублей.", Some(1)), hit(5000, "Без говорящего.", None)], &[]);
        assert_eq!(m[0].role, "system");
        assert!(m[1].content.contains("[1:05] Говорящий 2: Это стоит сто рублей."));
        assert!(m[1].content.contains("[0:05] Без говорящего."));
        assert!(m[1].content.ends_with("Вопрос: Сколько стоит?"));
    }

    #[test]
    fn sentences_are_split_after_terminal_punctuation_only_before_space() {
        assert_eq!(split_sentences("Раз. Два! Три? Четыре… Пять"), vec!["Раз.", "Два!", "Три?", "Четыре…", "Пять"]);
        assert_eq!(split_sentences("Версия 3.5 вышла. Да"), vec!["Версия 3.5 вышла.", "Да"]);
        assert!(split_sentences("   ").is_empty());
    }

    #[test]
    fn extractive_answer_takes_best_sentences_in_recording_order() {
        let hits = [
            hit(0, "Сегодня хорошая погода. Бюджет проекта составляет миллион рублей. Обсудим отпуск.", None),
            hit(30_000, "Срок по бюджету согласован. Всё остальное неважно.", None),
        ];
        let a = extractive_answer("Какой бюджет проекта?", &hits);
        assert_eq!(a, "Бюджет проекта составляет миллион рублей. Срок по бюджету согласован.");
    }

    #[test]
    fn extractive_answer_falls_back_to_first_sentence_without_matches() {
        let hits = [hit(0, "Первое предложение. Второе предложение.", None)];
        assert_eq!(extractive_answer("квантовая гравитация", &hits), "Первое предложение.");
        assert_eq!(extractive_answer("что-то", &[]), "");
    }

    #[test]
    fn no_hits_means_not_found_without_asking_the_model() {
        let (url, count) = serve(vec![Reply::ok_chat("не должно быть вызвано")]);
        let a = answer("вопрос", &[], Some(&client(&url)), &[]);
        assert_eq!((a.text.as_str(), a.source), (NOT_FOUND, Source::Extractive));
        assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn without_client_answer_comes_from_phrases() {
        let a = answer("Какой бюджет?", &[hit(0, "Бюджет миллион рублей.", None)], None, &[]);
        assert_eq!((a.text.as_str(), a.source, a.llm_error), ("Бюджет миллион рублей.", Source::Extractive, None));
    }

    #[test]
    fn model_answer_is_used_when_available() {
        let (url, _) = serve(vec![Reply::ok_chat("Миллион рублей.")]);
        let a = answer("Какой бюджет?", &[hit(0, "Бюджет миллион рублей.", None)], Some(&client(&url)), &[]);
        assert_eq!((a.text.as_str(), a.source, a.llm_error), ("Миллион рублей.", Source::Llm, None));
    }

    #[test]
    fn falls_back_to_phrases_when_model_times_out_or_fails() {
        let hits = [hit(0, "Бюджет миллион рублей.", None)];
        let (url, _) = serve(vec![Reply::ok_chat("поздно").slow(Duration::from_millis(1500))]);
        let a = answer("Какой бюджет?", &hits, Some(&client(&url)), &[]);
        assert_eq!((a.text.as_str(), a.source), ("Бюджет миллион рублей.", Source::Extractive));
        assert!(a.llm_error.unwrap().contains("не ответила"));

        let (url, _) = serve(vec![Reply::status("500 Internal Server Error", "сбой")]);
        let a = answer("Какой бюджет?", &hits, Some(&client(&url)), &[]);
        assert_eq!(a.source, Source::Extractive);
        assert!(a.llm_error.unwrap().contains("500"));

        let (url, _) = serve(vec![Reply::ok_chat("   ")]);
        let a = answer("Какой бюджет?", &hits, Some(&client(&url)), &[]);
        assert!(a.llm_error.unwrap().contains("пустой"));
    }
}
