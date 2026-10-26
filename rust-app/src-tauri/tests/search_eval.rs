//! Оценка поиска на заранее подготовленном эталоне: запись совещания и вопросы с
//! ожидаемыми отрезками (`tests/fixtures/`). Поиск по словам проверяется всегда,
//! гибридный (со смысловой частью) — тестом с `#[ignore]`, он качает/читает модель.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rust_app_lib::search::embed::{Embedder, EmbeddingIndex};
use rust_app_lib::search::index::{Hit, SearchIndex};
use rust_app_lib::transcribe::whisper::Segment;
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    names: HashMap<String, u32>,
    segments: Vec<Segment>,
}

#[derive(Deserialize)]
struct Question {
    q: String,
    seg_from: usize,
    seg_to: usize,
    top: usize,
    speaker: Option<u32>,
}

#[derive(Deserialize)]
struct Questions {
    lexical: Vec<Question>,
    semantic: Vec<Question>,
    irrelevant: Vec<String>,
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
}

fn load() -> (Fixture, Questions) {
    let read = |name: &str| std::fs::read_to_string(fixtures().join(name)).unwrap();
    (
        serde_json::from_str(&read("meeting_transcript.json")).unwrap(),
        serde_json::from_str(&read("meeting_questions.json")).unwrap(),
    )
}

/// Результат попадает в отрезок, если пересекается с временем допустимых сегментов.
fn hits_range(hit: &Hit, q: &Question) -> bool {
    let (from, to) = (q.seg_from as u64 * 8000, q.seg_to as u64 * 8000 + 7600);
    hit.start_ms < to && hit.end_ms > from
}

/// Возвращает вопросы, на которые поиск ответил неверно (с описанием).
fn failures(
    index: &SearchIndex,
    mut embedder: Option<&mut Embedder>,
    names: &HashMap<String, u32>,
    questions: &[Question],
) -> Vec<String> {
    let mut bad = Vec::new();
    for q in questions {
        let hits = index.search(&q.q, 3, embedder.as_deref_mut(), names);
        let ok = hits.iter().take(q.top).any(|h| hits_range(h, q))
            && q.speaker.is_none_or(|s| hits.iter().all(|h| h.speaker == Some(s)));
        if !ok {
            bad.push(format!("{:?}: получено {:?}", q.q, hits.iter().map(|h| (h.start_ms, h.end_ms)).collect::<Vec<_>>()));
        }
    }
    bad
}

#[test]
fn lexical_search_finds_expected_parts() {
    let (fx, qs) = load();
    let index = SearchIndex::new(fx.segments);
    let bad = failures(&index, None, &fx.names, &qs.lexical);
    assert!(bad.is_empty(), "поиск по словам промахнулся:\n{}", bad.join("\n"));
}

#[test]
fn irrelevant_questions_find_nothing() {
    let (fx, qs) = load();
    let index = SearchIndex::new(fx.segments);
    for q in &qs.irrelevant {
        assert!(index.search(q, 3, None, &fx.names).is_empty(), "{q}");
    }
}

/// Гибридный поиск на вопросах с другими словами (синонимы). Нужен `EMBED_TEST_CACHE`
/// (каталог `fastembed`). Запуск: `cargo test --test search_eval -- --ignored`.
#[test]
#[ignore]
fn hybrid_search_handles_synonyms_and_keeps_lexical_quality() {
    let (fx, qs) = load();
    let cache = PathBuf::from(std::env::var("EMBED_TEST_CACHE").unwrap());
    let mut embedder = Embedder::new(&cache).unwrap();
    let plain = SearchIndex::new(fx.segments.clone());
    let embeddings: EmbeddingIndex = plain.build_embeddings(&mut embedder).unwrap();
    let hybrid = SearchIndex::new(fx.segments).with_embeddings(Some(embeddings));
    assert!(hybrid.has_embeddings());

    let semantic_plain = failures(&plain, None, &fx.names, &qs.semantic);
    let semantic_hybrid = failures(&hybrid, Some(&mut embedder), &fx.names, &qs.semantic);
    println!("только слова не нашёл: {semantic_plain:#?}");
    println!("гибрид не нашёл: {semantic_hybrid:#?}");
    assert!(semantic_hybrid.is_empty(), "гибридный поиск промахнулся:\n{}", semantic_hybrid.join("\n"));
    assert!(semantic_hybrid.len() < semantic_plain.len() || semantic_plain.is_empty());

    let lexical = failures(&hybrid, Some(&mut embedder), &fx.names, &qs.lexical);
    assert!(lexical.is_empty(), "гибрид ухудшил поиск по словам:\n{}", lexical.join("\n"));
}
