//! Гибридный поиск по записи: BM25 по словам плюс смысловое сходство эмбеддингов
//! (F4) и вопросы по говорящему (F5).
//!
//! Логика перенесена из удалённой Python-версии (`git show d2d1f30:app.py`, функция `search`).

use std::collections::HashMap;

use super::bm25::{Bm25, tokenize};
use super::chunks::{Chunk, DEFAULT_TARGET_MS, make_chunks};
use super::embed::{EmbedError, Embedder, EmbeddingIndex};
use crate::transcribe::whisper::Segment;

/// Вес оценки по словам и по смыслу в итоговой оценке.
const LEX_WEIGHT: f32 = 0.55;
const SEM_WEIGHT: f32 = 0.45;
/// Окно без совпадений слов считается подходящим, если смысловое сходство выше порога.
const SEM_RELEVANT: f32 = 0.38;
/// Окна, пересекающиеся больше этой доли более короткого, считаются одним результатом.
const MAX_OVERLAP: f32 = 0.4;
/// Результат сужается до реплик по теме, но не короче этого.
const MIN_HIT_MS: u64 = 8_000;
/// Запас по краям результата для прослушивания.
const PAD_MS: u64 = 300;

/// Найденный отрезок записи.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Hit {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub score: f32,
    /// Говорящий, если весь результат принадлежит одному.
    pub speaker: Option<u32>,
}

/// Индекс одной записи: сегменты, окна, BM25 и (необязательно) эмбеддинги.
pub struct SearchIndex {
    segments: Vec<Segment>,
    chunks: Vec<Chunk>,
    bm25: Bm25,
    embeddings: Option<EmbeddingIndex>,
}

impl SearchIndex {
    /// Строит индекс без эмбеддингов: поиск только по словам.
    pub fn new(segments: Vec<Segment>) -> Self {
        let chunks = make_chunks(&segments, DEFAULT_TARGET_MS);
        let docs: Vec<Vec<String>> = chunks.iter().map(|c| tokenize(&c.text)).collect();
        Self { bm25: Bm25::new(&docs), segments, chunks, embeddings: None }
    }

    /// Окна записи (для построения эмбеддингов снаружи).
    pub fn chunks(&self) -> &[Chunk] {
        &self.chunks
    }

    /// Прикрепляет готовые эмбеддинги окон. Если число векторов не совпало с числом окон
    /// (запись пересчитана), они отбрасываются.
    pub fn with_embeddings(mut self, embeddings: Option<EmbeddingIndex>) -> Self {
        self.embeddings = embeddings.filter(|e| e.vectors.len() == self.chunks.len());
        self
    }

    /// Считает эмбеддинги всех окон.
    pub fn build_embeddings(&self, embedder: &mut Embedder) -> Result<EmbeddingIndex, EmbedError> {
        let texts: Vec<&str> = self.chunks.iter().map(|c| c.text.as_str()).collect();
        Ok(EmbeddingIndex::new(embedder.embed(&texts)?))
    }

    pub fn has_embeddings(&self) -> bool {
        self.embeddings.is_some()
    }

    /// Ищет до `k` отрезков по вопросу. `embedder` нужен только для смысловой части;
    /// без него или без индекса эмбеддингов работает поиск по словам.
    /// `names` — имена говорящих (в нижнем регистре) для вопросов вида «что сказал Иван».
    pub fn search(
        &self,
        question: &str,
        k: usize,
        embedder: Option<&mut Embedder>,
        names: &HashMap<String, u32>,
    ) -> Vec<Hit> {
        let (speaker, content) = detect_speaker(question, names);
        let mut q = tokenize(&content);
        q.retain(|t| !SPEAKER_WORDS.iter().any(|w| t.starts_with(w)));

        let n = self.chunks.len();
        let lex = if q.is_empty() { vec![0.0; n] } else { self.bm25.scores(&q) };
        let max = lex.iter().cloned().fold(0.0f32, f32::max);
        let lexn: Vec<f32> = lex.iter().map(|&s| if max > 0.0 { s / max } else { 0.0 }).collect();

        let sem = match (&self.embeddings, embedder, content.trim().is_empty()) {
            (Some(index), Some(e), false) => {
                e.embed(&[content.as_str()]).ok().and_then(|v| v.into_iter().next()).map(|qv| index.scores(&qv))
            }
            _ => None,
        };

        let eligible = |i: usize| match speaker {
            Some(s) => self.chunk_segments(i).iter().any(|g| g.speaker == Some(s)),
            None => true,
        };
        let score: Vec<f32> = (0..n)
            .map(|i| match &sem {
                Some(sem) => LEX_WEIGHT * lexn[i] + SEM_WEIGHT * sem[i],
                None => lexn[i],
            })
            .collect();
        let relevant = |i: usize| match &sem {
            Some(sem) => lexn[i] > 0.0 || sem[i] > SEM_RELEVANT,
            None => lexn[i] > 0.0,
        };

        // Вопрос только про говорящего («что сказал Иван»): слов по теме нет, берём
        // его реплики по порядку записи.
        let speaker_only = speaker.is_some() && q.is_empty();

        let mut order: Vec<usize> =
            (0..n).filter(|&i| eligible(i) && (speaker_only || relevant(i))).collect();
        if speaker_only {
            order.sort_by_key(|&i| self.chunks[i].start_ms);
        } else {
            order.sort_by(|&a, &b| score[b].total_cmp(&score[a]).then(a.cmp(&b)));
        }

        // Дубли отсеиваем по сузившимся отрезкам: два соседних окна часто сводятся к одной реплике.
        let mut hits: Vec<Hit> = Vec::new();
        for i in order {
            let hit = self.refine(i, &q, speaker, score[i]);
            let clash = hits.iter().any(|o| {
                let overlap = hit.end_ms.min(o.end_ms).saturating_sub(hit.start_ms.max(o.start_ms));
                let shorter = (hit.end_ms - hit.start_ms).min(o.end_ms - o.start_ms);
                overlap as f32 > MAX_OVERLAP * shorter as f32
            });
            if !clash {
                hits.push(hit);
            }
            if hits.len() >= k {
                break;
            }
        }
        hits
    }

    fn chunk_segments(&self, i: usize) -> &[Segment] {
        &self.segments[self.chunks[i].seg_from..self.chunks[i].seg_to]
    }

    /// Сужает окно до реплик, где говорят о теме вопроса (и, если задан, только
    /// реплик нужного говорящего).
    fn refine(&self, i: usize, q: &[String], speaker: Option<u32>, score: f32) -> Hit {
        let part = self.chunk_segments(i);
        let usable: Vec<usize> = (0..part.len())
            .filter(|&p| speaker.is_none() || part[p].speaker == speaker)
            .collect();
        let qs: std::collections::HashSet<&String> = q.iter().collect();
        let hits: Vec<usize> = usable
            .iter()
            .map(|&p| tokenize(&part[p].text).iter().filter(|t| qs.contains(t)).count())
            .collect();

        let (lo, hi) = match hits.iter().enumerate().max_by_key(|&(p, &h)| (h, std::cmp::Reverse(p))) {
            Some((best, &h)) if h > 0 => {
                // Расширяем от лучшей реплики к соседям с большим числом совпадений,
                // пока отрезок не станет достаточно длинным.
                let (mut lo, mut hi) = (best, best);
                let len = |lo: usize, hi: usize| part[usable[hi]].end_ms - part[usable[lo]].start_ms;
                while len(lo, hi) < MIN_HIT_MS && (lo > 0 || hi + 1 < usable.len()) {
                    let left = if lo > 0 { hits[lo - 1] as i64 } else { -1 };
                    let right = if hi + 1 < usable.len() { hits[hi + 1] as i64 } else { -1 };
                    if right >= left {
                        hi += 1;
                    } else {
                        lo -= 1;
                    }
                }
                (lo, hi)
            }
            // Совпадений слов нет (нашлось по смыслу или по говорящему): всё окно.
            _ => (0, usable.len().saturating_sub(1)),
        };

        let chosen: Vec<&Segment> = usable.iter().map(|&p| &part[p]).collect();
        if chosen.is_empty() {
            let c = &self.chunks[i];
            return Hit { start_ms: c.start_ms, end_ms: c.end_ms, text: c.text.clone(), score, speaker };
        }
        let seg = &chosen[lo..=hi];
        let first_speaker = seg[0].speaker;
        let one_speaker = seg.iter().all(|s| s.speaker == first_speaker);
        Hit {
            start_ms: seg[0].start_ms.saturating_sub(PAD_MS),
            end_ms: seg[seg.len() - 1].end_ms + PAD_MS,
            text: seg.iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" "),
            score,
            speaker: if one_speaker { first_speaker } else { None },
        }
    }
}

/// Слова вопроса про говорящего, которые не должны искаться в тексте.
const SPEAKER_WORDS: &[&str] = &["говоря", "спикер", "собеседник"];

/// Находит в вопросе говорящего: «говорящий 2», «спикер 3» (номер с единицы, как его видит
/// пользователь) или имя из `names`. Возвращает номер говорящего (с нуля, как в расшифровке)
/// и вопрос без упоминания говорящего.
pub fn detect_speaker(question: &str, names: &HashMap<String, u32>) -> (Option<u32>, String) {
    let words: Vec<&str> = question.split_whitespace().collect();
    let clean = |w: &str| {
        w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().replace('ё', "е")
    };
    let mut speaker = None;
    let mut skip = vec![false; words.len()];
    for (idx, w) in words.iter().enumerate() {
        let lw = clean(w);
        if SPEAKER_WORDS.iter().any(|p| lw.starts_with(p)) {
            // Номер ставят после слова («говорящий 2») или перед ним («2 говорящий»).
            let num = |j: usize| words.get(j).and_then(|x| clean(x).parse::<u32>().ok());
            let found = num(idx + 1).map(|n| (idx + 1, n)).or_else(|| {
                idx.checked_sub(1).and_then(|p| num(p).map(|n| (p, n)))
            });
            if let Some((pos, n)) = found.filter(|&(_, n)| n >= 1) {
                speaker = Some(n - 1);
                skip[idx] = true;
                skip[pos] = true;
            }
        } else if let Some(&s) = names.iter().find(|(name, _)| name_matches(name, &lw)).map(|(_, s)| s) {
            speaker = Some(s);
            skip[idx] = true;
        }
    }
    let rest: Vec<&str> =
        words.iter().zip(&skip).filter(|&(_, &s)| !s).map(|(w, _)| *w).collect();
    (speaker, rest.join(" "))
}

/// Имя в вопросе стоит в любом падеже («Ивана», «Ивану»): сравниваем по общей основе,
/// отбрасывая до двух последних букв, но не короче трёх.
fn name_matches(name: &str, word: &str) -> bool {
    let (name, word) = (name.to_lowercase().replace('ё', "е"), word.replace('ё', "е"));
    if name == word {
        return true;
    }
    let stem = |s: &str| -> String {
        let n = s.chars().count();
        s.chars().take(n.saturating_sub(2).max(3).min(n)).collect()
    };
    word.chars().count() >= 3 && stem(&name) == stem(&word)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start_ms: u64, end_ms: u64, text: &str, speaker: Option<u32>) -> Segment {
        Segment { start_ms, end_ms, text: text.into(), speaker }
    }

    /// Запись из трёх тем, на каждую ~30 с, чтобы окна не пересекались по теме.
    fn recording() -> Vec<Segment> {
        let mut v = Vec::new();
        let mut t = 0;
        let mut add = |text: &str, sp: u32| {
            v.push(seg(t, t + 10_000, text, Some(sp)));
            t += 10_000;
        };
        add("Сегодня обсуждаем бюджет проекта и расходы на оборудование", 0);
        add("Бюджет согласован, расходы не превысят миллион рублей", 1);
        add("Оборудование закупим у нового поставщика в марте", 0);
        add("Теперь про отпуск: я планирую поехать к морю в августе", 1);
        add("Отпуск лучше брать летом, пока нет больших проектов", 0);
        add("Море в августе тёплое, билеты нужно покупать заранее", 1);
        add("Последний вопрос касается нового сотрудника в отделе продаж", 0);
        add("Сотрудник выходит на работу в понедельник утром", 1);
        add("Продажи в этом квартале выросли на двадцать процентов", 0);
        v
    }

    fn no_names() -> HashMap<String, u32> {
        HashMap::new()
    }

    #[test]
    fn finds_relevant_part_by_words_in_other_forms() {
        let idx = SearchIndex::new(recording());
        let hits = idx.search("Какой бюджет у проекта?", 3, None, &no_names());
        assert!(!hits.is_empty());
        assert!(hits[0].text.to_lowercase().contains("бюджет"));
        assert!(hits[0].start_ms < 30_000, "{hits:?}");
        let hits = idx.search("когда отпуск у моря", 3, None, &no_names());
        assert!(hits[0].text.contains("отпуск") || hits[0].text.contains("моря"));
    }

    #[test]
    fn unrelated_question_gives_nothing() {
        let idx = SearchIndex::new(recording());
        assert!(idx.search("квантовая гравитация", 3, None, &no_names()).is_empty());
        assert!(idx.search("", 3, None, &no_names()).is_empty());
    }

    #[test]
    fn results_do_not_overlap_each_other_and_respect_k() {
        let idx = SearchIndex::new(recording());
        let hits = idx.search("бюджет оборудование отпуск продажи", 2, None, &no_names());
        assert!(hits.len() <= 2);
        if hits.len() == 2 {
            let (a, b) = (&hits[0], &hits[1]);
            let overlap = a.end_ms.min(b.end_ms).saturating_sub(a.start_ms.max(b.start_ms));
            assert!(overlap < 10_000, "{a:?} {b:?}");
        }
    }

    #[test]
    fn hit_is_narrowed_to_the_topic_and_padded() {
        let idx = SearchIndex::new(recording());
        let h = &idx.search("билеты заранее", 1, None, &no_names())[0];
        assert!(h.text.contains("билеты"));
        assert!(h.start_ms <= 50_000 && h.end_ms >= 60_000);
        // Не вся запись: сужено до окна.
        assert!(h.end_ms - h.start_ms < 60_000);
    }

    #[test]
    fn speaker_number_in_question_filters_replies() {
        let idx = SearchIndex::new(recording());
        // «говорящий 2» — второй, то есть номер 1 в разметке.
        let hits = idx.search("что говорящий 2 сказал про отпуск", 3, None, &no_names());
        assert!(!hits.is_empty());
        for h in &hits {
            assert_eq!(h.speaker, Some(1), "{h:?}");
            assert!(!h.text.contains("Отпуск лучше брать"), "{h:?}");
        }
        assert!(hits[0].text.contains("отпуск") || hits[0].text.contains("августе"));
    }

    #[test]
    fn speaker_name_in_any_case_selects_speaker() {
        let idx = SearchIndex::new(recording());
        let names = HashMap::from([("иван".to_string(), 0u32), ("мария".to_string(), 1u32)]);
        let h = idx.search("Что Иван сказал про бюджет?", 2, None, &names);
        assert!(!h.is_empty() && h.iter().all(|x| x.speaker == Some(0)), "{h:?}");
        let h = idx.search("что говорила Мария про море", 2, None, &names);
        assert!(!h.is_empty() && h.iter().all(|x| x.speaker == Some(1)), "{h:?}");
        let h = idx.search("что сказал Ивану Петр про бюджет", 2, None, &names);
        assert!(h.iter().all(|x| x.speaker == Some(0)), "{h:?}");
    }

    #[test]
    fn question_only_about_speaker_returns_their_replies_in_order() {
        let idx = SearchIndex::new(recording());
        let names = HashMap::from([("мария".to_string(), 1u32)]);
        let hits = idx.search("что сказала Мария?", 2, None, &names);
        assert_eq!(hits.len(), 2);
        assert!(hits[0].start_ms < hits[1].start_ms);
        assert!(hits.iter().all(|h| h.speaker == Some(1)));
    }

    #[test]
    fn unknown_speaker_gives_nothing() {
        let idx = SearchIndex::new(recording());
        assert!(idx.search("что сказал говорящий 7 про бюджет", 3, None, &no_names()).is_empty());
    }

    #[test]
    fn detect_speaker_parses_numbers_names_and_cleans_question() {
        let names = HashMap::from([("иван".to_string(), 3u32)]);
        assert_eq!(detect_speaker("Что сказал спикер 1?", &names), (Some(0), "Что сказал".into()));
        assert_eq!(detect_speaker("а второй 2 говорящий что", &names).0, Some(1));
        assert_eq!(detect_speaker("Ивану нужен бюджет", &names), (Some(3), "нужен бюджет".into()));
        assert_eq!(detect_speaker("говорящий 0 что", &names).0, None);
        assert_eq!(detect_speaker("просто вопрос", &names), (None, "просто вопрос".into()));
        // Слово «говорящий» без номера ничего не фильтрует.
        assert_eq!(detect_speaker("говорящий сказал", &names).0, None);
    }

    #[test]
    fn mismatched_embeddings_are_dropped_and_search_still_works() {
        let idx = SearchIndex::new(recording())
            .with_embeddings(Some(EmbeddingIndex::new(vec![vec![1.0, 0.0]])));
        assert!(!idx.has_embeddings());
        assert!(!idx.search("бюджет", 1, None, &no_names()).is_empty());
        let n = idx.chunks().len();
        let ok = SearchIndex::new(recording())
            .with_embeddings(Some(EmbeddingIndex::new(vec![vec![1.0, 0.0]; n])));
        assert!(ok.has_embeddings());
        // Без эмбеддера смысловая часть пропускается.
        assert!(!ok.search("бюджет", 1, None, &no_names()).is_empty());
    }

    #[test]
    fn empty_recording_has_no_hits() {
        let idx = SearchIndex::new(vec![]);
        assert!(idx.search("что угодно", 3, None, &no_names()).is_empty());
    }
}
