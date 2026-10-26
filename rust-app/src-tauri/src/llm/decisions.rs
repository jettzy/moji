//! Проверка пунктов о решениях в общем ответе (PLAN L8). Модель иногда выдаёт обсуждение
//! или собственный вывод за «решили». Каждый такой пункт сверяется с текстом записи:
//! если его смысловые слова не нашлись вместе ни в одном месте расшифровки, пункт убирается.
//! Проверенные пункты привязываются к месту записи, их можно прослушать.

use std::collections::HashSet;

use super::general::cited_times;
use crate::search::index::Hit;
use crate::transcribe::whisper::Segment;

/// Сколько подряд идущих фраз расшифровки считается одним местом: решение часто разнесено по репликам.
const WINDOW: usize = 3;
/// Какая доля значащих слов пункта должна найтись в одном месте записи.
const MIN_SHARE: f64 = 0.6;
/// Слово короче этого не считается значащим.
const MIN_WORD: usize = 4;
/// Слова считаются формами одного слова, если у них общее начало не короче этого.
const MIN_PREFIX: usize = 4;
/// Окно вокруг названного моделью времени, в миллисекундах.
const NEAR_MS: u64 = 20_000;

/// Признаки пункта о решении (после приведения к нижнему регистру и «ё» → «е»).
const DECISION_MARKERS: &[&str] = &["реши", "решен", "договор", "утверд", "постанов", "принят", "согласов", "одобри"];

/// Слова сомнения: если рядом с пунктом только они, это обсуждение, а не решение.
const HEDGES: &[&str] = &[
    "возможно", "может быть", "наверное", "вероятно", "предлагаю", "предложение", "предложил", "давайте подумаем",
    "пока не", "не уверен", "сомнева", "посмотрим", "обдума", "надо подумать", "если получится", "не факт",
];

/// Слова согласия и итога: с ними сомнение рядом не мешает.
const AGREEMENT: &[&str] =
    &["реши", "решен", "договор", "согласн", "согласил", "утверд", "принято", "делаем", "итак", "окончательно", "постанов"];

/// Слова, которые ничего не говорят о содержании пункта.
const STOP: &[&str] = &[
    "решили", "решено", "решение", "решения", "договорились", "договоренность", "утвердили", "принято",
    "согласовали", "одобрили", "также", "затем", "после", "перед", "будет", "будут", "нужно", "надо",
    "чтобы", "которые", "который", "которая", "этого", "этой", "этот", "очень", "только", "время",
    "записи", "записе", "участники", "участник", "говорящий", "говорящие", "обсуждали", "обсуждалось",
];

fn normalize(text: &str) -> String {
    text.to_lowercase().replace('ё', "е")
}

/// Значащие слова текста.
fn words(text: &str) -> HashSet<String> {
    normalize(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= MIN_WORD && !STOP.contains(w) && !w.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect()
}

/// Одно слово в разных формах: общее начало не короче четырёх знаков и не короче 70% короткого слова.
/// Так «Игорь» и «Игорю», «перенести» и «перенесли» совпадают, а «перенести» и «переговоры» нет.
fn similar(a: &str, b: &str) -> bool {
    let prefix = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    let shorter = a.chars().count().min(b.chars().count());
    prefix >= MIN_PREFIX && prefix * 10 >= shorter * 7
}

/// Сколько слов пункта нашлось среди слов места записи.
fn matched(claim: &HashSet<String>, place: &HashSet<String>) -> usize {
    claim.iter().filter(|w| place.iter().any(|p| similar(w, p))).count()
}

/// Числа из текста (последовательности цифр).
fn numbers(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(str::to_string).collect()
}

/// Имена в тексте: слова с большой буквы не в начале предложения.
fn names(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut sentence_start = true;
    for token in text.split_whitespace() {
        let word: String = token.chars().filter(|c| c.is_alphanumeric()).collect();
        if !sentence_start && word.chars().next().is_some_and(char::is_uppercase) && word.chars().count() >= MIN_WORD {
            out.push(normalize(&word));
        }
        sentence_start = token.ends_with(['.', '!', '?', ':']);
    }
    out
}

/// Строка со словами о решении.
fn is_decision_line(line: &str) -> bool {
    let n = normalize(line);
    DECISION_MARKERS.iter().any(|m| n.contains(m))
}

/// Заголовок блока («Решили:», «**Решения**», «## Договорённости»).
fn heading_of_decisions(line: &str) -> bool {
    let t = line.trim().trim_start_matches(['#', '*', ' ']).trim_end_matches(['*', ' ']);
    let n = normalize(t);
    let short = t.chars().count() <= 40;
    // Заголовок: оканчивается двоеточием, выделен «**» или начинается с «#». Пункт списка «* решили…» заголовком не считается.
    let marked = line.trim_start().starts_with("**") || line.trim_start().starts_with('#');
    short && (t.ends_with(':') || marked) && ["реши", "решен", "договор"].iter().any(|m| n.starts_with(m))
}

fn is_list_item(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with(['-', '*', '•', '–', '—']) || (t.chars().next().is_some_and(|c| c.is_ascii_digit()) && t.contains(['.', ')']))
}

/// Строка без маркера списка, времени в скобках и лишних пробелов.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in line.chars() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out = out.trim().trim_start_matches(['-', '*', '•', '–', '—', ' ']).trim();
    // Номер пункта нумерованного списка («7. », «3) ») не часть смысла: иначе он считался бы названным числом.
    let digits = out.chars().take_while(char::is_ascii_digit).count();
    let out = match out[digits..].chars().next() {
        Some('.' | ')') if digits > 0 && digits <= 2 => out[digits + 1..].trim_start(),
        _ => out,
    };
    out.trim_end_matches(['*', ' ']).to_string()
}

/// Лучшее место записи для пункта: (индекс первой фразы окна, доля найденных слов, найдено слов).
fn best_window(claim: &HashSet<String>, windows: &[(usize, HashSet<String>)]) -> Option<(usize, f64, usize)> {
    windows
        .iter()
        .map(|(i, set)| {
            let m = matched(claim, set);
            (*i, m as f64 / claim.len() as f64, m)
        })
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal).then(b.0.cmp(&a.0)))
}

/// Подтверждён ли пункт текстом записи; возвращает фразу, на которую он опирается.
/// Нужно, чтобы нашлось не меньше 60% значащих слов пункта в одном месте записи и чтобы
/// названные в пункте цифры там же были (если в расшифровке цифры вообще есть).
fn support(line: &str, segments: &[Segment], windows: &[(usize, HashSet<String>)]) -> Option<usize> {
    let text = plain(line);
    let claim = words(&text);
    if claim.is_empty() {
        return None;
    }
    // Время, которое назвала модель, проверяется первым: окно вокруг него предпочтительнее.
    let mut candidates: Vec<(usize, f64, usize)> = Vec::new();
    for t in cited_times(line) {
        let near = |s: &&Segment| s.start_ms + NEAR_MS >= t && s.start_ms <= t + NEAR_MS;
        let around: HashSet<String> = segments.iter().filter(near).flat_map(|s| words(&s.text)).collect();
        if let Some(i) = segments.iter().position(|s| near(&s)) {
            let m = matched(&claim, &around);
            candidates.push((i, m as f64 / claim.len() as f64, m));
        }
    }
    candidates.extend(best_window(&claim, windows));
    candidates.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let (window_start, share, found) = *candidates.first()?;
    let index = window_start;
    let enough = if claim.len() <= 2 { found == claim.len() } else { found >= 2 && share >= MIN_SHARE };
    if !enough {
        return None;
    }
    // Точнее: из фраз окна берём ту, где слов пункта больше всего.
    let index = (index..(index + WINDOW).min(segments.len()))
        .max_by_key(|&i| (matched(&claim, &words(&segments[i].text)), std::cmp::Reverse(i)))
        .unwrap_or(index);
    // Цифры: если в этом месте записи есть цифры, названные в пункте должны там быть.
    let place = segments[window_start..(window_start + WINDOW).min(segments.len())].iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    let (claimed, present) = (numbers(&text), numbers(&place));
    if !present.is_empty() && !claimed.is_empty() && !claimed.iter().all(|n| present.contains(n)) {
        return None;
    }
    // Обсуждение не решение: в самой фразе есть сомнение, а в ней и следующей нет ни согласия, ни итога.
    // Сомнение ищется только в самой фразе: в соседней оно чаще относится к другому.
    let own = normalize(&segments[index].text);
    let near_text = segments[index..(index + 2).min(segments.len())].iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
    let near = normalize(&near_text);
    if HEDGES.iter().any(|h| own.contains(h)) && !AGREEMENT.iter().any(|a| near.contains(a)) {
        return None;
    }
    // Имена не выдумываются: каждое названное имя должно быть в этом месте записи.
    let place_words = words(&place);
    if names(&text).iter().any(|n| !place_words.iter().any(|p| similar(n, p))) {
        return None;
    }
    Some(index)
}

/// Проверяет пункты о решениях в тексте ответа. Возвращает исправленный текст и места записи,
/// на которые опираются оставленные пункты. Если ни одного пункта о решениях нет, текст не меняется.
pub fn verify_decisions(body: &str, segments: &[Segment]) -> (String, Vec<Hit>) {
    if segments.is_empty() {
        return (body.to_string(), Vec::new());
    }
    let windows: Vec<(usize, HashSet<String>)> = (0..segments.len())
        .map(|i| (i, segments[i..(i + WINDOW).min(segments.len())].iter().flat_map(|s| words(&s.text)).collect()))
        .collect();

    let mut out: Vec<String> = Vec::new();
    let mut hits: Vec<Hit> = Vec::new();
    let mut dropped = 0usize;
    // Внутри блока «Решили:» проверяется каждый пункт списка.
    let mut in_block = false;
    // Индекс заголовка блока в `out` и сколько пунктов под ним осталось.
    let mut block: Option<(usize, usize)> = None;

    for line in body.lines() {
        if heading_of_decisions(line) {
            in_block = true;
            block = Some((out.len(), 0));
            out.push(line.to_string());
            continue;
        }
        if in_block && line.trim().is_empty() {
            in_block = false;
        }
        let item = is_list_item(line);
        let check = (in_block && item) || (item && is_decision_line(line));
        let inline = !item && is_decision_line(line) && line.chars().count() <= 240;
        if !(check || inline) {
            if in_block && !item && !line.trim().is_empty() {
                // Обычный абзац после заголовка блока: блок закончился.
                in_block = false;
            }
            out.push(line.to_string());
            continue;
        }
        match support(line, segments, &windows) {
            Some(index) => {
                let s = &segments[index];
                let text = plain(line);
                // Время из пункта убирается: место записи доступно по кнопке под ответом.
                out.push(if item { format!("• {text}") } else { text.clone() });
                if !hits.iter().any(|h| h.start_ms == s.start_ms) {
                    hits.push(Hit { start_ms: s.start_ms, end_ms: s.end_ms, text, score: 1.0, speaker: s.speaker });
                }
                if in_block {
                    if let Some((_, kept)) = block.as_mut() {
                        *kept += 1;
                    }
                }
            }
            None => dropped += 1,
        }
    }

    // Блок, в котором не осталось пунктов, заменяется пояснением.
    if let Some((at, 0)) = block {
        if dropped > 0 {
            out[at] = "В записи не нашлось прямых решений: пункты, которые предложила модель, не подтвердились текстом.".to_string();
            dropped = 0;
        }
    }
    let mut text = out.join("\n").trim().to_string();
    if dropped > 0 {
        text.push_str("\n\nЧасть пунктов о решениях убрана: они не подтвердились текстом записи.");
    }
    (text, hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start_ms: u64, text: &str) -> Segment {
        Segment { start_ms, end_ms: start_ms + 8_000, text: text.into(), speaker: None }
    }

    fn record() -> Vec<Segment> {
        vec![
            seg(0, "Начинаем встречу, сегодня обсуждаем релиз и бюджет."),
            seg(10_000, "Релиз веб-версии переносим на пятницу, тестировщикам нужно больше времени."),
            seg(20_000, "Согласны, значит, перенесли релиз на пятницу."),
            seg(60_000, "Бюджет на тестирование выделим, закупку устройств сделаем до конца месяца."),
            seg(70_000, "Ответственный за закупку Игорь, договорились."),
            seg(90_000, "Про мобильное приложение пока думаем, возможно выпустим позже."),
        ]
    }

    #[test]
    fn supported_decisions_stay_and_unsupported_are_dropped() {
        let body = "В записи обсуждали релиз.\n\nРешили:\n- перенесли релиз на пятницу [0:20]\n- закупку устройств доверили Игорю\n- наняли двух новых разработчиков для проекта";
        let (text, hits) = verify_decisions(body, &record());
        assert!(text.contains("• перенесли релиз на пятницу"), "{text}");
        assert!(!text.contains("[0:20]"), "время убирается: {text}");
        assert!(text.contains("закупку устройств доверили Игорю"), "{text}");
        assert!(!text.contains("разработчиков"), "{text}");
        assert!(text.contains("Часть пунктов о решениях убрана"), "{text}");
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn invented_name_makes_the_item_unsupported() {
        // Всё остальное в записи есть, но исполнитель выдуман.
        let ok = "Решили:\n- перенести релиз на пятницу, закупку поручили Игорю";
        let bad = "Решили:\n- перенести релиз на пятницу, закупку поручили Анне";
        assert!(verify_decisions(ok, &record()).0.contains("Игорю"));
        let (text, _) = verify_decisions(bad, &record());
        assert!(!text.contains("Анне"), "{text}");
    }

    #[test]
    fn hedged_discussion_is_not_a_decision() {
        // В записи только «возможно выпустим позже»: это обсуждение, решения нет.
        let (text, hits) = verify_decisions("Решили:
- выпустить мобильное приложение позже", &record());
        assert!(text.contains("не нашлось прямых решений"), "{text}");
        assert!(hits.is_empty());
        // Если рядом есть согласие, сомнение не мешает.
        let agreed = vec![seg(0, "Возможно, выпустим мобильное приложение позже."), seg(8_000, "Да, согласны, так и сделаем.")];
        assert!(verify_decisions("Решили:
- выпустить мобильное приложение позже", &agreed).0.contains("• выпустить"));
    }

    #[test]
    fn doubt_in_a_neighbouring_phrase_does_not_drop_a_real_decision() {
        // Найдено на живой записи (PLAN L10): в соседней реплике было «пока не», решение отбрасывалось.
        let segs = vec![
            seg(0, "Ещё одно решение: поддержку первой линии передаём подрядчику с первого числа."),
            seg(10_000, "Пока не ясно, как будем считать обращения, потом посмотрим."),
        ];
        let (text, hits) = verify_decisions("Решили:\n- Поддержка первой линии передается подрядчику с первого числа.", &segs);
        assert!(text.contains("• Поддержка первой линии"), "{text}");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn block_without_confirmed_items_is_replaced_by_a_plain_statement() {
        let body = "Обсуждали релиз.\n\n**Решили:**\n- запустить рекламную кампанию в соцсетях\n- повысить цены на подписку\n\nВ целом встреча прошла спокойно.";
        let (text, hits) = verify_decisions(body, &record());
        assert!(text.contains("В записи не нашлось прямых решений"), "{text}");
        assert!(!text.contains("рекламную"), "{text}");
        assert!(text.contains("В целом встреча прошла спокойно."));
        assert!(!text.contains("Часть пунктов"), "лишнего пояснения нет: {text}");
        assert!(hits.is_empty());
    }

    #[test]
    fn inline_decision_sentences_are_checked_too() {
        let ok = "Решили перенести релиз на пятницу.";
        let bad = "Решили закрыть офис в Казани.";
        assert!(verify_decisions(ok, &record()).0.contains("перенести релиз"));
        let (text, _) = verify_decisions(&format!("{ok}\n{bad}"), &record());
        assert!(!text.contains("Казани"), "{text}");
    }

    #[test]
    fn list_item_with_decision_word_is_checked_outside_a_block() {
        let (text, hits) = verify_decisions("В записи обсуждались сроки.\n* решили выпустить релиз в пятницу", &record());
        assert!(text.ends_with("• решили выпустить релиз в пятницу"), "{text}");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn answer_without_decisions_is_not_touched() {
        let body = "В записи обсуждали релиз и бюджет.\n• сроки выпуска\n• расходы на тестирование";
        let (text, hits) = verify_decisions(body, &record());
        assert_eq!(text, body);
        assert!(hits.is_empty());
        assert_eq!(verify_decisions("Решили всё.", &[]).0, "Решили всё.");
    }

    #[test]
    fn numbers_must_match_when_the_record_has_digits() {
        let segs = vec![seg(0, "Бюджет на тестирование 300 тысяч рублей."), seg(10_000, "Закупка устройств до конца месяца.")];
        let ok = "Решили выделить 300 тысяч на тестирование.";
        let bad = "Решили выделить 500 тысяч на тестирование.";
        assert!(verify_decisions(ok, &segs).0.contains("300 тысяч"));
        assert!(!verify_decisions(bad, &segs).0.contains("500"));
        // Расшифровка записала число словами: цифры проверить нельзя, пункт остаётся.
        let words_only = vec![seg(0, "Бюджет на тестирование триста тысяч рублей.")];
        assert!(verify_decisions(ok, &words_only).0.contains("300 тысяч"));
    }

    #[test]
    fn plain_removes_list_marker_and_time() {
        assert_eq!(plain("  - решили выпустить [1:05] в четверг "), "решили выпустить в четверг");
        assert_eq!(plain("**Решили**"), "Решили");
        assert_eq!(plain("7. Поддержку передать подрядчику"), "Поддержку передать подрядчику");
        assert_eq!(plain("12) с 1.5 процента"), "с 1.5 процента", "дробное число не трогаем");
        assert_eq!(plain("19 числа демонстрация"), "19 числа демонстрация");
    }

    #[test]
    fn list_number_is_not_taken_for_a_claimed_number() {
        // Найдено на живой записи (PLAN L10): в расшифровке есть цифры, номер пункта «7» там не встречался.
        let segs = vec![seg(0, "Решили передать поддержку первой линии подрядчику, пункт 12 в плане.")];
        let (text, hits) = verify_decisions("Решили:\n7. Поддержку первой линии передать подрядчику", &segs);
        assert!(text.contains("• Поддержку первой линии"), "{text}");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn words_ignore_short_stop_and_case_and_forms_are_similar() {
        let w = words("Решили перенести БЮДЖЕТА на ёлку 300");
        assert!(w.contains("перенести") && w.contains("бюджета") && w.contains("елку"));
        assert!(!w.contains("решили") && !w.contains("300") && !w.contains("на"), "{w:?}");
        assert!(similar("игорю", "игорь") && similar("бюджета", "бюджет") && similar("перенести", "перенесли"));
        assert!(!similar("перенести", "переговоры") && !similar("релиз", "реклама"));
    }

    #[test]
    fn heading_detection() {
        assert!(heading_of_decisions("Решили:"));
        assert!(heading_of_decisions("**Решения**"));
        assert!(heading_of_decisions("## Договорённости"));
        assert!(!heading_of_decisions("Решили выпустить релиз в пятницу, а тестирование отложить"));
    }
}
