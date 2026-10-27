//! Сквозная проверка языковой модели на настоящем `llama-server`: установка сборок llama.cpp,
//! скачивание модели, запуск, поиск по эталону и ответ. Нужны сеть и гигабайты места, поэтому
//! тест `#[ignore]`.
//!
//! Переменные: `LLM_E2E_BASE` — каталог для сборок и моделей;
//! `LLM_E2E_MODEL` — id модели каталога (по умолчанию `gemma-4-e4b`) или `ollama:<имя>`;
//! `LLM_E2E_MODE` — `auto` (по умолчанию), `gpu`, `cpu`.
//! Запуск: `cargo test --test llm_e2e -- --ignored --nocapture`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use rust_app_lib::llm::answer::{Source, answer};
use rust_app_lib::llm::client::{ChatClient, REQUEST_TIMEOUT};
use rust_app_lib::llm::install;
use rust_app_lib::llm::models::{LlmChoice, default_ollama_dir, resolve};
use rust_app_lib::llm::server::{Build, LlamaServer, ServerConfig};
use rust_app_lib::search::index::SearchIndex;
use rust_app_lib::transcribe::whisper::{DeviceMode, Segment};
use serde::Deserialize;

#[derive(Deserialize)]
struct Fixture {
    segments: Vec<Segment>,
}

/// Убирает CUDA Toolkit из PATH процесса: проверяем, что сборке хватает скачанных библиотек.
fn strip_cuda_from_path() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let kept: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|p| !p.to_string_lossy().to_lowercase().contains("nvidia gpu computing toolkit"))
        .collect();
    // SAFETY: тест однопоточный на момент изменения окружения.
    unsafe { std::env::set_var("PATH", std::env::join_paths(kept).unwrap()) };
}

#[test]
#[ignore]
fn real_install_download_start_and_answer() {
    let base = PathBuf::from(std::env::var("LLM_E2E_BASE").expect("LLM_E2E_BASE"));
    let model_spec = std::env::var("LLM_E2E_MODEL").unwrap_or_else(|_| "gemma-4-e4b".into());
    let mode = match std::env::var("LLM_E2E_MODE").as_deref() {
        Ok("gpu") => DeviceMode::GpuOnly,
        Ok("cpu") => DeviceMode::CpuOnly,
        _ => DeviceMode::Auto,
    };
    strip_cuda_from_path();

    let cancel = AtomicBool::new(false);
    let llama = base.join("llama");
    let models = base.join("models");
    let mut report = |what: &str, done: u64, total: u64| {
        if total > 0 && (done == total || done % (64 << 20) < (256 << 10)) {
            println!("  {what}: {} из {} МБ", done >> 20, total >> 20);
        }
    };
    for build in [Build::Cpu, Build::Cuda] {
        if mode == DeviceMode::CpuOnly && build == Build::Cuda {
            continue;
        }
        let t = Instant::now();
        install::install(&llama, build, &cancel, &mut report).unwrap();
        println!("сборка {build:?} установлена за {} с", t.elapsed().as_secs());
    }

    let choice = match model_spec.strip_prefix("ollama:") {
        Some(name) => LlmChoice::Ollama(name.to_string()),
        None => {
            let m = rust_app_lib::llm::models::LlmModel::find(&model_spec).expect("id модели");
            let t = Instant::now();
            m.download(&models, &cancel, &mut |d, t| report(m.file_name, d, t)).unwrap();
            println!("модель {} готова за {} с", m.title, t.elapsed().as_secs());
            LlmChoice::Catalog(model_spec.clone())
        }
    };
    let model_path = resolve(&choice, &models, default_ollama_dir().as_deref()).unwrap();
    println!("файл модели: {}", model_path.display());

    let cfg = ServerConfig { model: model_path, ctx_size: 4096, log_dir: base.join("logs"), cuda_dir: None };
    let t = Instant::now();
    let (server, build) =
        LlamaServer::start_by_device(&llama, mode, &cfg, Duration::from_secs(300)).unwrap();
    println!("сервер запущен ({build:?}) за {} с на {}", t.elapsed().as_secs(), server.base_url());

    let fixture: Fixture = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/meeting_transcript.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let index = SearchIndex::new(fixture.segments);
    let client = ChatClient::new(&server.base_url(), REQUEST_TIMEOUT, 1);

    for question in [
        "Сколько денег осталось на оборудование и хватит ли на серверы?",
        "Почему нельзя сдвигать релиз?",
        "Что решили с праздником?",
    ] {
        let hits = index.search(question, 3, None, &HashMap::new());
        let t = Instant::now();
        let a = answer(question, &hits, Some(&client), &[]);
        println!("\nВопрос: {question}\nОтвет ({:?}, {:.1} с): {}", a.source, t.elapsed().as_secs_f32(), a.text);
        assert_eq!(a.source, Source::Llm, "модель не ответила: {:?}", a.llm_error);
        assert!(!a.text.is_empty());
    }
}
