//! Компоненты, которые приложение скачивает при первом запуске: модель Whisper, модели
//! определения говорящих, смысловой поиск, движок llama.cpp и языковая модель.
//! Модуль знает, что уже установлено и что скачать, и качает по одному компоненту
//! с общим прогрессом в байтах. Интерфейс только показывает его.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use serde::Serialize;

use crate::diarize::models as diarize_models;
use crate::llm::install;
use crate::llm::models::{LlmChoice, LlmModel, resolve};
use crate::llm::server::Build;
use crate::llm::setup::{self, ModelOption};
use crate::search::embed::{Embedder, cache_dir};
use crate::settings::Settings;
use crate::storage::Storage;
use crate::transcribe::models::{MODELS, ModelSpec, download_model};
use crate::transcribe::whisper::DeviceMode;

pub const WHISPER: &str = "whisper";
pub const CUDA: &str = "cuda";
pub const DIARIZE: &str = "diarize";
pub const SEARCH: &str = "search";
pub const LLAMA: &str = "llama";
pub const LLM: &str = "llm";

/// Порядок установки: сначала то, без чего расшифровка не работает.
pub const ORDER: &[&str] = &[WHISPER, CUDA, DIARIZE, SEARCH, LLAMA, LLM];

/// Компонент модели Whisper: `whisper:small`. Каждую модель можно скачать отдельно (N1).
pub fn whisper_id(name: &str) -> String {
    format!("{WHISPER}:{name}")
}

/// Вид компонента: `whisper` для `whisper:small`, у остальных совпадает с `id`.
pub fn kind(id: &str) -> &str {
    id.split_once(':').map_or(id, |(k, _)| k)
}

/// Место компонента в порядке установки. Неизвестные идут в конец.
pub fn order_key(id: &str) -> usize {
    ORDER.iter().position(|k| *k == kind(id)).unwrap_or(ORDER.len())
}

/// Модели Whisper, которые предлагаются пользователю (`tiny` только для тестов).
const OFFERED: &[&str] = &["small", "medium", "large-v3"];

/// Размер смыслового поиска на диске. Скачивает его библиотека без прогресса, поэтому приблизительно.
const SEARCH_SIZE: u64 = 240_000_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Component {
    pub id: String,
    pub title: String,
    pub description: String,
    /// Сколько скачать, байт. 0, если всё уже на месте.
    pub size: u64,
    pub installed: bool,
    /// Без него приложение не работает.
    pub required: bool,
    /// Прогресс в байтах известен (у смыслового поиска нет).
    pub measurable: bool,
}

/// Что нужно знать об окружении.
pub struct Context<'a> {
    pub storage: &'a Storage,
    pub settings: &'a Settings,
    pub ollama_dir: Option<&'a Path>,
}

/// Свободное место на диске, где лежит `path` (берётся ближайший существующий каталог).
/// `None`, если узнать не удалось: тогда скачивание не блокируется.
pub fn free_space(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        unsafe extern "system" {
            fn GetDiskFreeSpaceExW(dir: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> i32;
        }
        let mut dir = path.to_path_buf();
        while !dir.exists() {
            if !dir.pop() {
                return None;
            }
        }
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut avail = 0u64;
        let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(avail)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        None
    }
}

/// Сколько места нужно под компонент: файл при скачивании плюс распакованная копия (архивы)
/// и запас на временные файлы.
pub fn space_needed(id: &str, size: u64) -> u64 {
    const MARGIN: u64 = 300_000_000;
    let factor_x10: u64 = match id {
        LLAMA => 25,
        CUDA => 23,
        DIARIZE | SEARCH => 15,
        _ => 10,
    };
    size * factor_x10 / 10 + MARGIN
}

fn gb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_000_000_000.0).replace('.', ",")
}

/// Проверка перед скачиванием: места должно хватить, иначе сообщение для пользователя.
pub fn ensure_space(dir: &Path, id: &str, size: u64) -> Result<(), String> {
    if size == 0 {
        return Ok(());
    }
    let need = space_needed(id, size);
    match free_space(dir) {
        Some(free) if free < need => Err(format!(
            "Не хватает места на диске: нужно около {} ГБ, свободно {} ГБ. Освободите место и повторите.",
            gb(need),
            gb(free)
        )),
        _ => Ok(()),
    }
}

/// Драйвер NVIDIA установлен (на Windows это `nvcuda.dll`). Без него CUDA-сборка бесполезна.
pub fn nvidia_driver_present() -> bool {
    cfg!(windows) && Path::new(r"C:\Windows\System32\nvcuda.dll").is_file()
}

/// Режим устройства для выбора сборок llama.cpp: в «Авто» без видеокарты CUDA-сборку не качаем.
fn builds_mode(mode: DeviceMode, nvidia: bool) -> DeviceMode {
    let metal = cfg!(all(target_os = "macos", target_arch = "aarch64"));
    if mode == DeviceMode::Auto && crate::transcribe::gpu_policy::prefer_cpu_for_auto(nvidia, metal) {
        DeviceMode::CpuOnly
    } else {
        mode
    }
}

fn missing_builds(ctx: &Context, nvidia: bool) -> Vec<Build> {
    setup::missing_builds(&ctx.storage.llama_dir(), builds_mode(ctx.settings.device, nvidia))
}

fn build_artifacts(builds: &[Build]) -> Vec<(String, u64)> {
    builds.iter().flat_map(|b| install::artifacts(*b)).map(|a| (a.name, a.size)).collect()
}

fn search_installed(models_dir: &Path) -> bool {
    let snapshots = cache_dir(models_dir)
        .join("models--Qdrant--paraphrase-multilingual-MiniLM-L12-v2-onnx-Q")
        .join("snapshots");
    std::fs::read_dir(snapshots).into_iter().flatten().flatten().any(|snap| {
        std::fs::read_dir(snap.path())
            .into_iter()
            .flatten()
            .flatten()
            .any(|f| f.path().extension().is_some_and(|e| e == "onnx"))
    })
}

fn llm_model(settings: &Settings) -> Option<&'static LlmModel> {
    match &settings.llm {
        LlmChoice::Catalog(id) => LlmModel::find(id),
        _ => None,
    }
}

/// Состояние всех компонентов для текущих настроек.
pub fn components(ctx: &Context) -> Vec<Component> {
    components_with(ctx, nvidia_driver_present())
}

pub fn components_with(ctx: &Context, nvidia: bool) -> Vec<Component> {
    let models = ctx.storage.models_dir();
    let mut out = Vec::new();

    // Выбранная модель обязательна, остальные можно скачать заранее, чтобы переключаться
    // между ними без ожидания. Порядок постоянный (по каталогу): при смене выбора строки
    // не переставляются под курсором.
    let chosen = |m: &ModelSpec| m.name == ctx.settings.whisper_model;
    let whisper = MODELS.iter().filter(|m| chosen(m) || OFFERED.contains(&m.name));
    for spec in whisper {
        let installed = spec.is_installed(&models);
        let quality = match spec.name {
            "tiny" => "Самая маленькая, только для проверки.",
            "small" => "Быстрая, хватает для чёткой речи.",
            "medium" => "Точнее на шуме и акцентах, медленнее small.",
            _ => "Самая точная, нужна видеокарта.",
        };
        out.push(Component {
            id: whisper_id(spec.name),
            title: format!("Распознавание речи, Whisper {}", spec.name),
            description: if chosen(spec) {
                format!("{quality} Выбрана для расшифровки, без неё записи не расшифруются.")
            } else {
                format!("{quality} Можно скачать заранее и переключаться без ожидания.")
            },
            size: if installed { 0 } else { spec.size },
            installed,
            required: chosen(spec),
            measurable: true,
        });
    }

    // Библиотеки CUDA нужны только на компьютере с драйвером NVIDIA и в сборке с GPU.
    if nvidia && cfg!(feature = "cuda") {
        let ready = install::cuda_runtime_installed(&ctx.storage.cuda_dir()) || crate::gpu_runtime::loaded();
        out.push(Component {
            id: CUDA.into(),
            title: "Библиотеки CUDA для видеокарты".into(),
            description: "Ускоряют расшифровку и ответы на видеокарте NVIDIA. Без них всё считается на процессоре, заметно медленнее.".into(),
            size: if ready { 0 } else { install::cuda_runtime_artifact().size },
            installed: ready,
            required: false,
            measurable: true,
        });
    }

    let diarize_missing: u64 =
        diarize_models::ALL.iter().filter(|m| !m.is_installed(&models)).map(|m| m.size).sum();
    out.push(Component {
        id: DIARIZE.into(),
        title: "Определение говорящих".into(),
        description: "Подписывает реплики по участникам разговора.".into(),
        size: diarize_missing,
        installed: diarize_models::all_installed(&models),
        required: false,
        measurable: true,
    });

    let search_ok = search_installed(&models);
    out.push(Component {
        id: SEARCH.into(),
        title: "Смысловой поиск".into(),
        description: "Находит в записи фразы по смыслу, а не только по точным словам.".into(),
        size: if search_ok { 0 } else { SEARCH_SIZE },
        installed: search_ok,
        required: false,
        measurable: false,
    });

    let builds = missing_builds(ctx, nvidia);
    let llama_bytes: u64 = build_artifacts(&builds).iter().map(|a| a.1).sum();
    out.push(Component {
        id: LLAMA.into(),
        title: "Движок языковой модели".into(),
        description: if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
            "Запускает модель, которая пишет ответы. Apple Silicon ускоряет ответы через Metal.".into()
        } else if cfg!(target_os = "macos") {
            "Запускает модель, которая пишет ответы. На Intel ответы считаются на процессоре.".into()
        } else if nvidia {
            "Запускает модель, которая пишет ответы. Видеокарта NVIDIA ускорит ответы.".into()
        } else {
            "Запускает модель, которая пишет ответы. Видеокарты NVIDIA не найдено, ответы будут считаться на процессоре.".into()
        },
        size: llama_bytes,
        installed: builds.is_empty(),
        required: false,
        measurable: true,
    });

    let model_ready = resolve(&ctx.settings.llm, &models, ctx.ollama_dir).is_ok();
    let base = "Пишет ответы на вопросы по записи. Без неё ответы собираются из найденных фраз.";
    let description = match llm_model(ctx.settings) {
        // Описание модели каталога несёт предупреждение, что лёгкая модель отвечает проще.
        Some(m) => format!("{base} {}", m.description),
        None => base.to_string(),
    };
    let (title, size) = match (&ctx.settings.llm, llm_model(ctx.settings)) {
        (_, Some(m)) => (format!("Языковая модель, {}", m.title), m.size),
        (LlmChoice::Ollama(name), _) => (format!("Языковая модель, {name} (Ollama)"), 0),
        _ => ("Языковая модель, свой файл".to_string(), 0),
    };
    out.push(Component {
        id: LLM.into(),
        title,
        description,
        size: if model_ready { 0 } else { size },
        installed: model_ready,
        required: false,
        measurable: true,
    });
    out
}

/// Варианты языковой модели для выбора на экране.
pub fn llm_options(ctx: &Context) -> Vec<ModelOption> {
    setup::model_options(&ctx.storage.models_dir(), ctx.ollama_dir)
}

/// Пересчёт прогресса по нескольким файлам в общий: `sizes` — файлы в порядке скачивания.
struct Overall {
    sizes: Vec<(String, u64)>,
}

impl Overall {
    fn total(&self) -> u64 {
        self.sizes.iter().map(|s| s.1).sum()
    }

    fn done(&self, file: &str, done: u64) -> u64 {
        let before: u64 = self.sizes.iter().take_while(|s| s.0 != file).map(|s| s.1).sum();
        before + done
    }
}

/// Скачивает один компонент. `progress(скачано, всего)` в байтах всего компонента.
pub fn install_component(
    id: &str,
    ctx: &Context,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), String> {
    let models = ctx.storage.models_dir();
    if let Some(c) = components(ctx).into_iter().find(|c| c.id == id) {
        ensure_space(ctx.storage.root(), kind(id), c.size)?;
    }
    if kind(id) == WHISPER {
        // `whisper` без имени — модель, выбранная в настройках.
        let name = id.split_once(':').map_or(ctx.settings.whisper_model.as_str(), |(_, n)| n);
        if ModelSpec::find(name).is_none() {
            return Err(format!("неизвестная модель whisper: {name}"));
        }
        return download_model(name, &models, cancel, progress).map(|_| ()).map_err(|e| e.to_string());
    }
    match id {
        CUDA => {
            install::install_cuda_runtime(&ctx.storage.llama_dir(), &ctx.storage.cuda_dir(), cancel, progress)
                .map_err(|e| e.to_string())?;
            // Подключаем сразу, чтобы GPU заработал без перезапуска.
            crate::gpu_runtime::preload(&ctx.storage.cuda_dir());
            Ok(())
        }
        DIARIZE => {
            let all = Overall {
                sizes: diarize_models::ALL.iter().map(|m| (m.file_name.to_string(), m.size)).collect(),
            };
            let total = all.total();
            diarize_models::download_missing(&models, cancel, &mut |file, done, _| {
                progress(all.done(file, done), total)
            })
            .map(|_| ())
            .map_err(|e| e.to_string())
        }
        SEARCH => {
            progress(0, 0);
            Embedder::new(&cache_dir(&models)).map(|_| ()).map_err(|e| e.to_string())
        }
        LLAMA => {
            let builds = missing_builds(ctx, nvidia_driver_present());
            let all = Overall { sizes: build_artifacts(&builds) };
            let total = all.total();
            let base = ctx.storage.llama_dir();
            for build in builds {
                install::install(&base, build, cancel, &mut |file, done, _| {
                    progress(all.done(file, done), total)
                })
                .map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        LLM => {
            let Some(model) = llm_model(ctx.settings) else {
                // Модель Ollama или свой файл не скачиваются: проверяем, что они на месте.
                return resolve(&ctx.settings.llm, &models, ctx.ollama_dir)
                    .map(|_| ())
                    .map_err(|e| e.to_string());
            };
            model.download(&models, cancel, progress).map(|_| ()).map_err(|e| e.to_string())
        }
        other => Err(format!("неизвестный компонент: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rust-app-provision-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn find<'a>(c: &'a [Component], id: &str) -> &'a Component {
        c.iter().find(|c| c.id == id).unwrap()
    }

    #[test]
    fn empty_install_needs_everything_and_whisper_is_required() {
        let dir = tmp("empty");
        let storage = Storage::open(dir.clone()).unwrap();
        let settings = Settings::default();
        let ctx = Context { storage: &storage, settings: &settings, ollama_dir: None };
        let c = components_with(&ctx, true);
        let ids: Vec<&str> = c.iter().map(|c| c.id.as_str()).collect();
        let expected_ids: &[&str] = if cfg!(feature = "cuda") {
            &["whisper:small", "whisper:medium", "whisper:large-v3", CUDA, DIARIZE, SEARCH, LLAMA, LLM]
        } else {
            &["whisper:small", "whisper:medium", "whisper:large-v3", DIARIZE, SEARCH, LLAMA, LLM]
        };
        assert_eq!(ids, expected_ids);
        let mut kinds: Vec<&str> = ids.iter().map(|i| kind(i)).collect();
        kinds.dedup();
        let expected_order: Vec<&str> = ORDER.iter().copied().filter(|id| *id != CUDA || cfg!(feature = "cuda")).collect();
        assert_eq!(kinds, expected_order);
        // Библиотеки CUDA могут быть уже загружены другим тестом этого процесса (CUDA в PATH).
        assert!(c.iter().filter(|c| c.id != CUDA).all(|c| !c.installed && c.size > 0));
        if cfg!(feature = "cuda") {
            assert_eq!(find(&c, CUDA).title, "Библиотеки CUDA для видеокарты");
        } else {
            assert!(c.iter().all(|c| c.id != CUDA), "CPU-сборка не предлагает библиотеки CUDA даже с драйвером NVIDIA");
        }
        assert!(components_with(&ctx, false).iter().all(|c| c.id != CUDA), "без драйвера NVIDIA CUDA не предлагается");
        assert!(find(&c, "whisper:small").required);
        assert!(c.iter().filter(|c| c.required).count() == 1, "обязательна только выбранная модель");
        assert_eq!(find(&c, "whisper:small").size, ModelSpec::find("small").unwrap().size);
        assert_eq!(find(&c, "whisper:large-v3").size, ModelSpec::find("large-v3").unwrap().size);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    #[cfg(not(target_os = "macos"))]
    fn llama_without_nvidia_downloads_only_cpu_build() {
        let dir = tmp("nonvidia");
        let storage = Storage::open(dir.clone()).unwrap();
        let settings = Settings::default();
        let ctx = Context { storage: &storage, settings: &settings, ollama_dir: None };
        let with = find(&components_with(&ctx, true), LLAMA).size;
        let without = find(&components_with(&ctx, false), LLAMA).size;
        assert!(without < 30_000_000, "{without}");
        assert!(with > 150_000_000, "{with}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn installed_whisper_model_has_zero_size() {
        let dir = tmp("whisper");
        let storage = Storage::open(dir.clone()).unwrap();
        let spec = ModelSpec::find("small").unwrap();
        fs::create_dir_all(storage.models_dir()).unwrap();
        let f = fs::File::create(spec.path_in(&storage.models_dir())).unwrap();
        f.set_len(spec.size).unwrap();
        let settings = Settings::default();
        let ctx = Context { storage: &storage, settings: &settings, ollama_dir: None };
        let all = components_with(&ctx, true);
        let w = find(&all, "whisper:small");
        assert!(w.installed);
        assert_eq!(w.size, 0);
        assert!(!find(&all, "whisper:medium").installed, "другие модели не скачаны");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn order_is_stable_chosen_is_required_and_tiny_is_offered_only_when_chosen() {
        let dir = tmp("chosen");
        let storage = Storage::open(dir.clone()).unwrap();
        let settings = Settings { whisper_model: "large-v3".into(), ..Settings::default() };
        let ctx = Context { storage: &storage, settings: &settings, ollama_dir: None };
        let c = components_with(&ctx, false);
        let whisper: Vec<_> =
            c.iter().filter(|c| kind(&c.id) == WHISPER).map(|c| (c.id.as_str(), c.required)).collect();
        assert_eq!(whisper, [("whisper:small", false), ("whisper:medium", false), ("whisper:large-v3", true)]);
        assert!(c[2].description.contains("Самая точная") && c[2].description.contains("Выбрана"), "{}", c[2].description);
        let settings = Settings { whisper_model: "tiny".into(), ..Settings::default() };
        let ctx = Context { storage: &storage, settings: &settings, ollama_dir: None };
        assert_eq!(components_with(&ctx, false)[0].id, "whisper:tiny");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn order_key_follows_kind() {
        assert_eq!(order_key("whisper:medium"), 0);
        assert_eq!(order_key(WHISPER), 0);
        assert!(order_key(CUDA) < order_key(LLM));
        assert_eq!(order_key("что-то"), ORDER.len());
        assert_eq!(kind("whisper:large-v3"), WHISPER);
        assert_eq!(kind(LLM), LLM);
    }

    #[test]
    fn overall_progress_adds_finished_files() {
        let o = Overall { sizes: vec![("a".into(), 10), ("b".into(), 30)] };
        assert_eq!(o.total(), 40);
        assert_eq!(o.done("a", 4), 4);
        assert_eq!(o.done("b", 5), 15);
    }

    #[test]
    fn space_check_uses_download_plus_unpacked_copy() {
        assert_eq!(space_needed(WHISPER, 1_000_000_000), 1_300_000_000);
        assert_eq!(space_needed(CUDA, 1_000_000_000), 2_600_000_000);
        assert_eq!(space_needed(LLAMA, 1_000_000_000), 2_800_000_000);
        // Нечего скачивать: проверка не нужна.
        assert!(ensure_space(Path::new("."), WHISPER, 0).is_ok());
        // Места на диске заведомо не хватит: сообщение называет нужное и свободное.
        if free_space(Path::new(".")).is_some() {
            let err = ensure_space(Path::new("."), WHISPER, u64::MAX / 100).unwrap_err();
            assert!(err.contains("Не хватает места") && err.contains("ГБ"), "{err}");
        }
        assert_eq!(gb(6_716_356_800), "6,7");
    }

    #[test]
    fn unknown_component_is_an_error() {
        let dir = tmp("unknown");
        let storage = Storage::open(dir.clone()).unwrap();
        let settings = Settings::default();
        let ctx = Context { storage: &storage, settings: &settings, ollama_dir: None };
        let r = install_component("нет", &ctx, &AtomicBool::new(false), &mut |_, _| {});
        assert!(r.unwrap_err().contains("неизвестный"));
        let r = install_component("whisper:нет", &ctx, &AtomicBool::new(false), &mut |_, _| {});
        assert!(r.unwrap_err().contains("неизвестная модель"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn missing_ollama_model_is_not_ready_and_not_downloaded() {
        let dir = tmp("ollama");
        let storage = Storage::open(dir.clone()).unwrap();
        let settings = Settings { llm: LlmChoice::Ollama("нет:1b".into()), ..Settings::default() };
        let ctx = Context { storage: &storage, settings: &settings, ollama_dir: None };
        let c = components_with(&ctx, true);
        let llm = find(&c, LLM);
        assert!(!llm.installed);
        assert_eq!(llm.size, 0);
        let _ = fs::remove_dir_all(dir);
    }
}
