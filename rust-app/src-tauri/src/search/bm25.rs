//! Поиск по словам: токенизация, стеммер Snowball для русского и BM25.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use rust_stemmers::{Algorithm, Stemmer};

/// Стоп-слова из удалённой Python-версии (частые слова и служебные слова вопросов).
const STOP_RU: &str = include_str!("stop_ru.txt");

fn stop_words() -> &'static HashSet<String> {
    static STOP: OnceLock<HashSet<String>> = OnceLock::new();
    STOP.get_or_init(|| STOP_RU.split_whitespace().map(normalize).collect())
}

/// Нижний регистр и «ё» → «е»: в расшифровке и вопросах они пишутся по-разному.
fn normalize(word: &str) -> String {
    word.to_lowercase().replace('ё', "е")
}

/// Слова текста в виде основ без стоп-слов и однобуквенных токенов.
pub fn tokenize(text: &str) -> Vec<String> {
    let stemmer = Stemmer::create(Algorithm::Russian);
    let stop = stop_words();
    normalize(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1 && !stop.contains(*w))
        .map(|w| stemmer.stem(w).into_owned())
        .collect()
}

/// BM25 по набору документов (окон). Параметры как в Python-версии.
#[derive(Debug, Clone)]
pub struct Bm25 {
    docs: Vec<HashMap<String, u32>>,
    lens: Vec<usize>,
    df: HashMap<String, usize>,
    avg_len: f32,
}

const K1: f32 = 1.5;
const B: f32 = 0.75;

impl Bm25 {
    /// Строится по уже токенизированным документам (`tokenize`).
    pub fn new(docs: &[Vec<String>]) -> Self {
        let mut tfs = Vec::with_capacity(docs.len());
        let mut df: HashMap<String, usize> = HashMap::new();
        for d in docs {
            let mut tf: HashMap<String, u32> = HashMap::new();
            for t in d {
                *tf.entry(t.clone()).or_default() += 1;
            }
            for t in tf.keys() {
                *df.entry(t.clone()).or_default() += 1;
            }
            tfs.push(tf);
        }
        let lens: Vec<usize> = docs.iter().map(Vec::len).collect();
        let total: usize = lens.iter().sum();
        let avg_len = if docs.is_empty() || total == 0 { 1.0 } else { total as f32 / docs.len() as f32 };
        Self { docs: tfs, lens, df, avg_len }
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    /// Оценка каждого документа для запроса (основы слов вопроса). Повторы в запросе не учитываются.
    pub fn scores(&self, query: &[String]) -> Vec<f32> {
        let n = self.docs.len() as f32;
        let uniq: HashSet<&String> = query.iter().collect();
        self.docs
            .iter()
            .zip(&self.lens)
            .map(|(tf, &len)| {
                let mut s = 0.0f32;
                for q in &uniq {
                    let Some(&f) = tf.get(*q) else { continue };
                    let df = self.df[*q] as f32;
                    let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
                    let f = f as f32;
                    s += idf * f * (K1 + 1.0) / (f + K1 * (1.0 - B + B * len as f32 / self.avg_len));
                }
                s
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(texts: &[&str]) -> Bm25 {
        let docs: Vec<Vec<String>> = texts.iter().map(|t| tokenize(t)).collect();
        Bm25::new(&docs)
    }

    #[test]
    fn tokenize_drops_stop_words_and_stems_forms_together() {
        // «договор» и «договоре» сводятся к одной основе, «в», «что» отброшены.
        assert_eq!(tokenize("в договоре")[0], tokenize("договор")[0]);
        assert!(tokenize("и в что он").is_empty());
        // «ё» и «е» одинаковы, регистр не важен.
        assert_eq!(tokenize("Всё"), tokenize("все").into_iter().collect::<Vec<_>>());
    }

    #[test]
    fn tokenize_splits_on_punctuation_and_keeps_digits() {
        let t = tokenize("Цена: 500 рублей, срок - 3 недели!");
        assert!(t.contains(&"500".to_string()));
        assert!(t.iter().any(|w| w.starts_with("цен")));
        assert!(t.iter().any(|w| w.starts_with("недел")));
    }

    #[test]
    fn matches_across_word_forms() {
        let idx = index(&["Мы обсудили бюджет проекта", "Погода сегодня хорошая", "Бюджет утвердили"]);
        let s = idx.scores(&tokenize("о бюджете"));
        assert!(s[0] > 0.0 && s[2] > 0.0);
        assert_eq!(s[1], 0.0);
    }

    #[test]
    fn rarer_word_scores_higher_and_short_doc_beats_long() {
        let idx = index(&[
            "бюджет бюджет",
            "бюджет и ещё очень много других слов про разные вещи вокруг нас",
            "совсем про другое",
        ]);
        let s = idx.scores(&tokenize("бюджет"));
        assert!(s[0] > s[1] && s[1] > s[2]);
        // Редкое слово весомее частого.
        let idx = index(&["кошка собака", "кошка", "кошка", "собака тапир"]);
        let cat = idx.scores(&tokenize("кошка"))[0];
        let tapir = idx.scores(&tokenize("тапир"))[3];
        assert!(tapir > cat);
    }

    #[test]
    fn empty_cases_do_not_panic() {
        let idx = Bm25::new(&[]);
        assert!(idx.is_empty() && idx.scores(&tokenize("что-то")).is_empty());
        let idx = index(&["", "слово"]);
        assert_eq!(idx.scores(&[]), vec![0.0, 0.0]);
        assert_eq!(idx.len(), 2);
    }

    #[test]
    fn repeated_query_words_do_not_inflate_score() {
        let idx = index(&["бюджет проекта"]);
        let a = idx.scores(&tokenize("бюджет"));
        let b = idx.scores(&tokenize("бюджет бюджет бюджет"));
        assert_eq!(a, b);
    }
}
