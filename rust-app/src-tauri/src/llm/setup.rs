//! Что нужно для языковой модели и чего не хватает.
//!
//! Если нужные сборки `llama-server` и модель уже есть на компьютере (в том числе модель из
//! установленной Ollama), ничего не скачивается. Всё недостающее перечисляется в плане
//! (`Plan`) с размерами, скачивание запускается отдельно и только по решению пользователя.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::install::{self, InstallError};
use super::models::{CATALOG, DEFAULT_MODEL, LlmChoice, LlmModel, list_ollama_models, resolve};
use super::server::{Build, gpu_supported};
use crate::transcribe::models::ModelError;
use crate::transcribe::whisper::DeviceMode;

/// Вариант модели в списке выбора.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelOption {
    pub choice: LlmChoice,
    pub title: String,
    pub description: String,
    /// Размер файла модели, байт.
    pub size: u64,
    /// Модель уже на компьютере, скачивать нечего.
    pub available: bool,
}

impl ModelOption {
    /// Сколько байт придётся скачать для этого варианта.
    pub fn download_size(&self) -> u64 {
        if self.available { 0 } else { self.size }
    }
}

/// Насколько имя модели Ollama подходит нам: Gemma лучше всего знает русский.
fn ollama_score(name: &str) -> u8 {
    let n = name.to_lowercase();
    if n.contains("embed") || n.contains("nomic") || n.contains("bge") || n.contains("minilm") {
        0
    } else if n.starts_with("gemma4") {
        4
    } else if n.starts_with("gemma3") {
        3
    } else if n.starts_with("gemma") {
        2
    } else {
        1
    }
}

/// Все варианты: сначала модели Ollama, найденные на компьютере (подходящие выше), затем
/// модели каталога (скачанные выше нескачанных).
pub fn model_options(models_dir: &Path, ollama_dir: Option<&Path>) -> Vec<ModelOption> {
    let mut ollama: Vec<_> = ollama_dir
        .map(list_ollama_models)
        .unwrap_or_default()
        .into_iter()
        .filter(|m| ollama_score(&m.name) > 0)
        .collect();
    ollama.sort_by(|a, b| ollama_score(&b.name).cmp(&ollama_score(&a.name)).then(b.size.cmp(&a.size)));

    let mut out: Vec<ModelOption> = ollama
        .into_iter()
        .map(|m| ModelOption {
            title: format!("{} (из Ollama)", m.name),
            description: "Уже скачана на этом компьютере, повторно качать не нужно.".into(),
            size: m.size,
            available: true,
            choice: LlmChoice::Ollama(m.name),
        })
        .collect();

    let mut catalog: Vec<ModelOption> = CATALOG
        .iter()
        .map(|m| ModelOption {
            choice: LlmChoice::Catalog(m.id.to_string()),
            title: m.title.to_string(),
            description: m.description.to_string(),
            size: m.size,
            available: m.is_installed(models_dir),
        })
        .collect();
    catalog.sort_by_key(|o| !o.available);
    out.extend(catalog);
    out
}

/// Какой вариант предложить. Ничего не скачивается, если есть что взять с компьютера:
/// 1) прежний выбор пользователя, если он ещё доступен;
/// 2) лучшая из найденных моделей Ollama;
/// 3) скачанная модель каталога;
/// 4) иначе модель каталога по умолчанию (её придётся скачать).
pub fn default_choice(previous: Option<&LlmChoice>, options: &[ModelOption]) -> LlmChoice {
    if let Some(prev) = previous {
        if options.iter().any(|o| &o.choice == prev && o.available) {
            return prev.clone();
        }
        // Файл, выбранный пользователем вручную, в списке не числится.
        if let LlmChoice::File(p) = prev {
            if p.is_file() {
                return prev.clone();
            }
        }
    }
    options
        .iter()
        .find(|o| o.available)
        .map(|o| o.choice.clone())
        .unwrap_or_else(|| LlmChoice::Catalog(DEFAULT_MODEL.id.to_string()))
}

/// Что нужно скачать, чтобы всё заработало.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Plan {
    /// Сборки llama.cpp.
    pub builds: Vec<Build>,
    /// Модель каталога.
    pub model: Option<LlmModel>,
    /// Сколько всего скачать, байт.
    pub bytes: u64,
}

impl Plan {
    /// Всё уже на месте.
    pub fn is_empty(&self) -> bool {
        self.builds.is_empty() && self.model.is_none()
    }
}

/// Сборки, которые надо скачать для режима устройства:
/// - «Только CPU»: CPU-сборка; «Только GPU»: CUDA-сборка;
/// - «Авто»: если нет ни одной сборки, обе (CUDA для видеокарты, CPU как запасная; CPU
///   занимает 24 МБ), иначе ничего: работает та, что есть.
/// На macOS arm64 один runtime обслуживает CPU и Metal, поэтому «Авто» скачивает его один раз.
/// На macOS x64 «Только GPU» ничего не скачивает: этот режим не поддерживается,
/// и запуск возвращает NoCudaBuild вместо незаметной подмены на CPU.
pub fn missing_builds(llama_base: &Path, mode: DeviceMode) -> Vec<Build> {
    let have = |b| install::is_installed(llama_base, b);
    if !gpu_supported() {
        return if matches!(mode, DeviceMode::GpuOnly) || have(Build::Cpu) { vec![] } else { vec![Build::Cpu] };
    }
    match mode {
        DeviceMode::CpuOnly => if have(Build::Cpu) { vec![] } else { vec![Build::Cpu] },
        DeviceMode::GpuOnly => if have(Build::Cuda) { vec![] } else { vec![Build::Cuda] },
        DeviceMode::Auto => {
            if have(Build::Cuda) || have(Build::Cpu) { vec![] }
            else if cfg!(target_os = "macos") { vec![Build::Cuda] }
            else { vec![Build::Cuda, Build::Cpu] }
        }
    }
}

/// План скачивания для выбранной модели и режима устройства.
pub fn plan(
    choice: &LlmChoice,
    mode: DeviceMode,
    llama_base: &Path,
    models_dir: &Path,
    ollama_dir: Option<&Path>,
) -> Plan {
    let builds = missing_builds(llama_base, mode);
    let model = match choice {
        LlmChoice::Catalog(id) => LlmModel::find(id).filter(|m| !m.is_installed(models_dir)).copied(),
        // Модель Ollama или свой файл не скачиваются: если их нет, это ошибка выбора, а не
        // повод качать другую модель.
        LlmChoice::Ollama(_) | LlmChoice::File(_) => None,
    };
    let bytes = model.map_or(0, |m| m.size)
        + builds
            .iter()
            .flat_map(|b| install::artifacts(*b))
            .map(|a| a.size)
            .sum::<u64>();
    // Ошибку выбора (нет такой модели в Ollama) план не прячет: её вернёт `resolve` при запуске.
    let _ = ollama_dir;
    Plan { builds, model, bytes }
}

#[derive(Debug)]
pub enum SetupError {
    Llama(InstallError),
    Model(ModelError),
}

impl std::fmt::Display for SetupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Llama(e) => write!(f, "llama.cpp: {e}"),
            Self::Model(e) => write!(f, "модель: {e}"),
        }
    }
}

impl std::error::Error for SetupError {}

/// Скачивает то, что перечислено в плане: сначала сборки, затем модель.
/// `progress(что, скачано, всего)`. Прерванное скачивание можно запустить снова: оно докачается.
pub fn download_plan(
    plan: &Plan,
    llama_base: &Path,
    models_dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, u64, u64),
) -> Result<(), SetupError> {
    for build in &plan.builds {
        install::install(llama_base, *build, cancel, progress).map_err(SetupError::Llama)?;
    }
    if let Some(model) = &plan.model {
        model
            .download(models_dir, cancel, &mut |d, t| progress(model.title, d, t))
            .map_err(SetupError::Model)?;
    }
    Ok(())
}

/// Готова ли выбранная конфигурация к запуску: путь к модели, если всё есть.
pub fn ready_model(
    choice: &LlmChoice,
    models_dir: &Path,
    ollama_dir: Option<&Path>,
) -> Option<PathBuf> {
    resolve(choice, models_dir, ollama_dir).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rust-app-setup-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn fake_ollama(dir: &Path, name: &str, tag: &str, size: u64) {
        let md = dir.join("manifests/registry.ollama.ai/library").join(name);
        fs::create_dir_all(&md).unwrap();
        fs::create_dir_all(dir.join("blobs")).unwrap();
        let digest = format!("sha256:{name}{tag}");
        fs::write(
            md.join(tag),
            format!(r#"{{"layers":[{{"mediaType":"application/vnd.ollama.image.model","digest":"{digest}","size":{size}}}]}}"#),
        )
        .unwrap();
        fs::write(dir.join("blobs").join(digest.replace(':', "-")), b"GGUF").unwrap();
    }

    /// Устанавливает «сборку»: исполняемый файл и метку версии.
    fn fake_build(base: &Path, build: Build) {
        let dir = base.join(build.dir_name());
        fs::create_dir_all(&dir).unwrap();
        fs::write(super::super::server::exe_path(base, build), b"EXE").unwrap();
        fs::write(dir.join(".installed"), install::LLAMA_TAG).unwrap();
    }

    /// Удаляет файл при выходе из теста: файл нужного размера реально занимает место на диске.
    struct RemoveOnDrop(PathBuf);

    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }

    /// Файл модели нужного размера без реального содержимого.
    fn fake_catalog_model(models: &Path, m: &LlmModel) -> RemoveOnDrop {
        fs::create_dir_all(models.join("llm")).unwrap();
        let f = fs::File::create(m.path_in(models)).unwrap();
        f.set_len(m.size).unwrap();
        RemoveOnDrop(m.path_in(models))
    }

    #[test]
    fn macos_plans_one_runtime_and_reuses_it_across_modes() {
        if !cfg!(target_os = "macos") { return; }
        let llama = tmp_dir("shared-runtime");
        assert_eq!(missing_builds(&llama, DeviceMode::CpuOnly), vec![Build::Cpu]);
        assert_eq!(missing_builds(&llama, DeviceMode::Auto), if gpu_supported() { vec![Build::Cuda] } else { vec![Build::Cpu] });
        assert_eq!(missing_builds(&llama, DeviceMode::GpuOnly), if gpu_supported() { vec![Build::Cuda] } else { vec![] });
        for build in [Build::Cpu, Build::Cuda] {
            fake_build(&llama, build);
            if gpu_supported() || build == Build::Cpu {
                for mode in [DeviceMode::Auto, DeviceMode::CpuOnly, DeviceMode::GpuOnly] {
                    assert!(missing_builds(&llama, mode).is_empty(), "{build:?}: {mode:?}");
                }
            }
            fs::remove_dir_all(&llama).unwrap();
        }
    }

    #[test]
    fn ollama_models_come_first_and_gemma_is_preferred_embeddings_hidden() {
        let (models, ollama) = (tmp_dir("o1-m"), tmp_dir("o1-o"));
        fake_ollama(&ollama, "gemma4", "12b", 7_000);
        fake_ollama(&ollama, "gemma2", "9b", 5_000);
        fake_ollama(&ollama, "llama3", "8b", 4_000);
        fake_ollama(&ollama, "nomic-embed-text", "latest", 300);
        let opts = model_options(&models, Some(&ollama));
        let titles: Vec<_> = opts.iter().map(|o| o.title.as_str()).collect();
        assert_eq!(
            titles[..3],
            ["gemma4:12b (из Ollama)", "gemma2:9b (из Ollama)", "llama3:8b (из Ollama)"]
        );
        assert!(!titles.iter().any(|t| t.contains("nomic")));
        assert!(opts[..3].iter().all(|o| o.available && o.download_size() == 0));
        // Затем каталог, пока не скачанный.
        assert!(opts[3..].iter().all(|o| !o.available && o.download_size() == o.size));
        assert_eq!(opts.len(), 3 + CATALOG.len());
    }

    #[test]
    fn default_prefers_previous_then_ollama_then_downloaded_then_recommended_download() {
        let (models, ollama) = (tmp_dir("d-m"), tmp_dir("d-o"));
        // Ничего нет: предлагаем модель каталога по умолчанию, её придётся скачать.
        let opts = model_options(&models, Some(&ollama));
        assert_eq!(default_choice(None, &opts), LlmChoice::Catalog("gemma-4-e4b".into()));
        // Скачана большая модель каталога: берём её, а не предлагаем скачать модель по умолчанию.
        let _model_file = fake_catalog_model(&models, &super::super::models::GEMMA_12B);
        let opts = model_options(&models, Some(&ollama));
        assert_eq!(default_choice(None, &opts), LlmChoice::Catalog("gemma-4-12b".into()));
        // Появилась Ollama: она важнее скачанной модели каталога.
        fake_ollama(&ollama, "gemma4", "12b", 7_000);
        let opts = model_options(&models, Some(&ollama));
        assert_eq!(default_choice(None, &opts), LlmChoice::Ollama("gemma4:12b".into()));
        // Прежний выбор пользователя сохраняется, пока доступен.
        let prev = LlmChoice::Catalog("gemma-4-12b".into());
        assert_eq!(default_choice(Some(&prev), &opts), prev);
        // Недоступный прежний выбор заменяется.
        let gone = LlmChoice::Ollama("исчезла:1b".into());
        assert_eq!(default_choice(Some(&gone), &opts), LlmChoice::Ollama("gemma4:12b".into()));
        // Свой файл остаётся, пока существует.
        let file = models.join("my.gguf");
        fs::write(&file, b"x").unwrap();
        assert_eq!(default_choice(Some(&LlmChoice::File(file.clone())), &opts), LlmChoice::File(file));
    }

    #[test]
    fn nothing_to_download_when_ollama_model_and_a_build_exist() {
        let (llama, models, ollama) = (tmp_dir("n-l"), tmp_dir("n-m"), tmp_dir("n-o"));
        fake_ollama(&ollama, "gemma4", "12b", 7_000);
        fake_build(&llama, if gpu_supported() { Build::Cuda } else { Build::Cpu });
        let choice = LlmChoice::Ollama("gemma4:12b".into());
        for mode in [DeviceMode::Auto, DeviceMode::GpuOnly] {
            let p = plan(&choice, mode, &llama, &models, Some(&ollama));
            assert!(p.is_empty() && p.bytes == 0, "{mode:?}: {p:?}");
        }
        assert!(ready_model(&choice, &models, Some(&ollama)).is_some());
        // «Только CPU» без CPU-сборки: докачать нужно только её (24 МБ), модель не трогаем.
        let p = plan(&choice, DeviceMode::CpuOnly, &llama, &models, Some(&ollama));
        let expected = if cfg!(target_os = "macos") { vec![] } else { vec![Build::Cpu] };
        assert_eq!((p.builds.clone(), p.model), (expected.clone(), None));
        assert_eq!(p.bytes, expected.iter().flat_map(|b| install::artifacts(*b)).map(|a| a.size).sum::<u64>());
    }

    #[test]
    fn plan_lists_exactly_what_is_missing_with_sizes() {
        let (llama, models) = (tmp_dir("p-l"), tmp_dir("p-m"));
        let choice = LlmChoice::Catalog("gemma-4-e4b".into());
        let p = plan(&choice, DeviceMode::Auto, &llama, &models, None);
        let expected = if !gpu_supported() { vec![Build::Cpu] }
            else if cfg!(target_os = "macos") { vec![Build::Cuda] }
            else { vec![Build::Cuda, Build::Cpu] };
        assert_eq!(p.builds, expected);
        assert_eq!(p.model.map(|m| m.id), Some("gemma-4-e4b"));
        let builds: u64 = expected.iter().flat_map(|b| install::artifacts(*b)).map(|a| a.size).sum();
        assert_eq!(p.bytes, builds + 4_215_695_776);
        if cfg!(target_os = "macos") {
            assert_eq!(builds, if gpu_supported() { 16_287_962 } else { 12_022_765 });
            let artifacts: Vec<_> = p.builds.iter().flat_map(|b| install::artifacts(*b)).collect();
            assert_eq!(artifacts.len(), 1, "один архив — один элемент суммарного прогресса");
        }
        assert!(!p.is_empty());

        // Одна из сборок стоит: в «Авто» её достаточно.
        fake_build(&llama, Build::Cpu);
        assert!(missing_builds(&llama, DeviceMode::Auto).is_empty());
        // На macOS arm64 установленный CPU runtime содержит Metal; x64 не поддерживает GPU.
        assert_eq!(missing_builds(&llama, DeviceMode::GpuOnly), if cfg!(target_os = "macos") { vec![] } else { vec![Build::Cuda] });

        // Модель скачана: в плане остаётся только то, чего нет.
        let _model_file = fake_catalog_model(&models, &super::super::models::GEMMA_E4B);
        let p = plan(&choice, DeviceMode::Auto, &llama, &models, None);
        assert!(p.is_empty());
    }

    #[test]
    fn missing_ollama_or_file_choice_is_never_replaced_by_a_download() {
        let (llama, models) = (tmp_dir("m-l"), tmp_dir("m-m"));
        fake_build(&llama, if gpu_supported() { Build::Cuda } else { Build::Cpu });
        for choice in [LlmChoice::Ollama("нет:1b".into()), LlmChoice::File(models.join("нет.gguf"))] {
            let p = plan(&choice, DeviceMode::Auto, &llama, &models, None);
            assert!(p.is_empty(), "{choice:?}");
            assert!(ready_model(&choice, &models, None).is_none());
        }
    }

    #[test]
    fn empty_plan_downloads_nothing_even_offline() {
        let (llama, models) = (tmp_dir("e-l"), tmp_dir("e-m"));
        let cancel = AtomicBool::new(false);
        let mut called = false;
        download_plan(&Plan::default(), &llama, &models, &cancel, &mut |_, _, _| called = true).unwrap();
        assert!(!called);
        assert!(!llama.join("downloads").exists() && !models.join("llm").exists());
    }
}
