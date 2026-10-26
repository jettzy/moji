//! Языковые модели (GGUF): каталог для скачивания, поиск моделей уже установленной Ollama
//! и выбор файла для `llama-server`.
//!
//! Каталог собран под ответы по-русски. Обе модели — Gemma 4 с квантованием, обученным с
//! учётом квантования (QAT, `UD-Q4_K_XL`): качество близко к полной точности при размере
//! 4–7 ГБ. Gemma хорошо работает с русским, а 12B помещается в 8 ГБ видеопамяти целиком
//! (проверено на RTX 5060 Ti 8 ГБ: ответ за 2–3 с).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use serde::{Deserialize, Serialize};

use crate::transcribe::models::{ModelError, download_file_resumable};

/// Модель из каталога. Размер и SHA-256 взяты из Hugging Face (API дерева файлов и
/// заголовки `X-Linked-Size`, `X-Linked-ETag`) 2026-10-26.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LlmModel {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub file_name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// Рекомендуемая: лучшее качество русского из доступного на видеокарте с 8 ГБ.
pub const GEMMA_12B: LlmModel = LlmModel {
    id: "gemma-4-12b",
    title: "Gemma 4 12B",
    description: "Лучшие ответы по-русски. Нужно около 8 ГБ видеопамяти или 12 ГБ оперативной памяти.",
    file_name: "gemma-4-12B-it-qat-UD-Q4_K_XL.gguf",
    url: "https://huggingface.co/unsloth/gemma-4-12B-it-qat-GGUF/resolve/main/gemma-4-12B-it-qat-UD-Q4_K_XL.gguf",
    size: 6_716_356_800,
    sha256: "90fd44e29e0d7cffeb0fd00dc73cfdab9ed0b0e95306ecf7821ea634c940c370",
};

/// Лёгкая: для слабых компьютеров и CPU.
pub const GEMMA_E4B: LlmModel = LlmModel {
    id: "gemma-4-e4b",
    title: "Gemma 4 E4B",
    description: "Лёгкая и быстрая, подходит для слабых компьютеров. Это модель попроще: ответы короче и менее точные, на длинных записях возможны пропуски. Для лучших ответов выберите Gemma 4 12B.",
    file_name: "gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf",
    url: "https://huggingface.co/unsloth/gemma-4-E4B-it-qat-GGUF/resolve/main/gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf",
    size: 4_215_695_776,
    sha256: "df0fd4ee07072c607c29a0a1cb4f98918426cca12f45a2776bdd6ee6d09a4de3",
};

/// Модель по умолчанию: лёгкая, запускается на любом компьютере (пользователя предупреждает её описание).
pub const DEFAULT_MODEL: LlmModel = GEMMA_E4B;

pub const CATALOG: &[LlmModel] = &[GEMMA_12B, GEMMA_E4B];

impl LlmModel {
    pub fn find(id: &str) -> Option<&'static LlmModel> {
        CATALOG.iter().find(|m| m.id == id)
    }

    pub fn path_in(&self, models_dir: &Path) -> PathBuf {
        models_dir.join("llm").join(self.file_name)
    }

    /// Файл на месте и нужного размера (сумма проверяется при скачивании).
    pub fn is_installed(&self, models_dir: &Path) -> bool {
        fs::metadata(self.path_in(models_dir)).map(|m| m.len() == self.size).unwrap_or(false)
    }

    /// Скачивает модель с докачкой после обрыва. `progress(скачано, всего)`.
    pub fn download(
        &self,
        models_dir: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf, ModelError> {
        fs::create_dir_all(models_dir.join("llm"))?;
        let dest = self.path_in(models_dir);
        if !self.is_installed(models_dir) {
            download_file_resumable(self.url, &dest, self.size, self.sha256, cancel, progress)?;
        }
        Ok(dest)
    }
}

/// Модель, уже скачанная в Ollama. Её файл — обычный GGUF, `llama-server` может его
/// открыть (проверено на `gemma4:12b`), но для новых архитектур это не гарантировано.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OllamaModel {
    /// Имя вида `gemma4:12b`.
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
}

/// Каталог моделей Ollama: `OLLAMA_MODELS` или `~/.ollama/models`.
pub fn default_ollama_dir() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("OLLAMA_MODELS").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".ollama").join("models"))
}

#[derive(Deserialize)]
struct Manifest {
    layers: Vec<Layer>,
}

#[derive(Deserialize)]
struct Layer {
    #[serde(rename = "mediaType")]
    media_type: String,
    digest: String,
    size: u64,
}

/// Модели из `ollama_dir`. Модели без GGUF-слоя и с отсутствующим файлом пропускаются.
/// Результат отсортирован по имени.
pub fn list_ollama_models(ollama_dir: &Path) -> Vec<OllamaModel> {
    let mut out = Vec::new();
    let library = ollama_dir.join("manifests").join("registry.ollama.ai").join("library");
    let Ok(names) = fs::read_dir(&library) else { return out };
    for name in names.flatten() {
        let Ok(tags) = fs::read_dir(name.path()) else { continue };
        for tag in tags.flatten() {
            let Ok(text) = fs::read_to_string(tag.path()) else { continue };
            let Ok(manifest) = serde_json::from_str::<Manifest>(&text) else { continue };
            let Some(layer) =
                manifest.layers.iter().find(|l| l.media_type == "application/vnd.ollama.image.model")
            else {
                continue;
            };
            let path = ollama_dir.join("blobs").join(layer.digest.replace(':', "-"));
            if path.is_file() {
                out.push(OllamaModel {
                    name: format!("{}:{}", name.file_name().to_string_lossy(), tag.file_name().to_string_lossy()),
                    path,
                    size: layer.size,
                });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Выбор модели в настройках.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LlmChoice {
    /// Модель из каталога по `id`.
    Catalog(String),
    /// Модель Ollama по имени (`gemma4:12b`).
    Ollama(String),
    /// Любой GGUF-файл.
    File(PathBuf),
}

impl Default for LlmChoice {
    fn default() -> Self {
        Self::Catalog(DEFAULT_MODEL.id.to_string())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ResolveError {
    UnknownCatalogId(String),
    /// Модель из каталога не скачана.
    NotDownloaded(String),
    OllamaModelNotFound(String),
    FileNotFound(PathBuf),
}

impl std::fmt::Display for ResolveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownCatalogId(id) => write!(f, "неизвестная модель: {id}"),
            Self::NotDownloaded(t) => write!(f, "модель «{t}» ещё не скачана"),
            Self::OllamaModelNotFound(n) => write!(f, "в Ollama нет модели {n}"),
            Self::FileNotFound(p) => write!(f, "файл модели не найден: {}", p.display()),
        }
    }
}

impl std::error::Error for ResolveError {}

/// Путь к GGUF-файлу выбранной модели.
pub fn resolve(
    choice: &LlmChoice,
    models_dir: &Path,
    ollama_dir: Option<&Path>,
) -> Result<PathBuf, ResolveError> {
    match choice {
        LlmChoice::Catalog(id) => {
            let m = LlmModel::find(id).ok_or_else(|| ResolveError::UnknownCatalogId(id.clone()))?;
            if m.is_installed(models_dir) {
                Ok(m.path_in(models_dir))
            } else {
                Err(ResolveError::NotDownloaded(m.title.to_string()))
            }
        }
        LlmChoice::Ollama(name) => ollama_dir
            .map(list_ollama_models)
            .and_then(|v| v.into_iter().find(|m| &m.name == name))
            .map(|m| m.path)
            .ok_or_else(|| ResolveError::OllamaModelNotFound(name.clone())),
        LlmChoice::File(p) if p.is_file() => Ok(p.clone()),
        LlmChoice::File(p) => Err(ResolveError::FileNotFound(p.clone())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rust-app-llmmodels-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Раскладка Ollama: manifests/registry.ollama.ai/library/<имя>/<тег> и blobs/sha256-<хэш>.
    fn fake_ollama(dir: &Path, name: &str, tag: &str, with_model_layer: bool, blob_exists: bool) {
        let manifest_dir = dir.join("manifests/registry.ollama.ai/library").join(name);
        fs::create_dir_all(&manifest_dir).unwrap();
        fs::create_dir_all(dir.join("blobs")).unwrap();
        let digest = format!("sha256:{name}{tag}");
        let media = if with_model_layer { "application/vnd.ollama.image.model" } else { "application/vnd.ollama.image.license" };
        let manifest = format!(r#"{{"layers":[{{"mediaType":"{media}","digest":"{digest}","size":123}}]}}"#);
        fs::write(manifest_dir.join(tag), manifest).unwrap();
        if blob_exists {
            fs::write(dir.join("blobs").join(digest.replace(':', "-")), b"GGUF").unwrap();
        }
    }

    #[test]
    fn catalog_is_sane_and_default_is_the_recommended_one() {
        for m in CATALOG {
            assert_eq!(m.sha256.len(), 64, "{}", m.id);
            assert!(m.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(m.url.starts_with("https://huggingface.co/") && m.url.ends_with(m.file_name));
            assert!(m.file_name.ends_with(".gguf") && m.size > 1_000_000_000);
        }
        assert_eq!(DEFAULT_MODEL.id, "gemma-4-e4b");
        assert!(LlmModel::find("gemma-4-e4b").is_some() && LlmModel::find("нет").is_none());
        assert!(GEMMA_12B.size > GEMMA_E4B.size);
        assert_eq!(LlmChoice::default(), LlmChoice::Catalog("gemma-4-e4b".into()));
    }

    #[test]
    fn installed_requires_exact_size_and_lives_in_llm_subfolder() {
        let dir = tmp_dir("inst");
        assert!(!GEMMA_E4B.is_installed(&dir));
        fs::create_dir_all(dir.join("llm")).unwrap();
        fs::write(GEMMA_E4B.path_in(&dir), b"short").unwrap();
        assert!(!GEMMA_E4B.is_installed(&dir));
        assert!(GEMMA_E4B.path_in(&dir).starts_with(dir.join("llm")));
    }

    #[test]
    fn ollama_models_are_listed_with_blob_paths_and_broken_ones_skipped() {
        let dir = tmp_dir("ollama");
        fake_ollama(&dir, "gemma4", "12b", true, true);
        fake_ollama(&dir, "gemma2", "9b", true, true);
        fake_ollama(&dir, "nomodel", "latest", false, true);
        fake_ollama(&dir, "missingblob", "latest", true, false);
        let list = list_ollama_models(&dir);
        assert_eq!(list.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), vec!["gemma2:9b", "gemma4:12b"]);
        assert_eq!(list[1].path, dir.join("blobs").join("sha256-gemma412b"));
        assert_eq!(list[1].size, 123);
        assert!(list_ollama_models(&dir.join("нет")).is_empty());
    }

    #[test]
    fn resolve_picks_the_right_file_or_explains_why_not() {
        let dir = tmp_dir("resolve");
        let ollama = tmp_dir("resolve-ollama");
        fake_ollama(&ollama, "gemma4", "12b", true, true);
        let file = dir.join("my.gguf");
        fs::write(&file, b"x").unwrap();

        assert_eq!(resolve(&LlmChoice::File(file.clone()), &dir, None).unwrap(), file);
        assert!(matches!(resolve(&LlmChoice::File(dir.join("нет.gguf")), &dir, None), Err(ResolveError::FileNotFound(_))));
        assert!(resolve(&LlmChoice::Ollama("gemma4:12b".into()), &dir, Some(&ollama)).is_ok());
        assert!(matches!(resolve(&LlmChoice::Ollama("x:1".into()), &dir, Some(&ollama)), Err(ResolveError::OllamaModelNotFound(_))));
        assert!(matches!(resolve(&LlmChoice::Ollama("gemma4:12b".into()), &dir, None), Err(ResolveError::OllamaModelNotFound(_))));
        assert!(matches!(resolve(&LlmChoice::Catalog("нет".into()), &dir, None), Err(ResolveError::UnknownCatalogId(_))));
        let err = resolve(&LlmChoice::default(), &dir, None).unwrap_err();
        assert!(matches!(err, ResolveError::NotDownloaded(_)));
        assert!(err.to_string().contains("не скачана"));
    }

    /// Модель из каталога (6,7 ГБ) целиком. Нужна сеть и место. Каталог моделей задаёт
    /// `LLM_TEST_MODELS_DIR`. Запуск: `cargo test real_llm_download -- --ignored`.
    #[test]
    #[ignore]
    fn real_llm_download() {
        let dir = PathBuf::from(std::env::var("LLM_TEST_MODELS_DIR").unwrap());
        let which = std::env::var("LLM_TEST_MODEL").unwrap_or_else(|_| "gemma-4-e4b".into());
        let m = LlmModel::find(&which).unwrap();
        let mut last = 0;
        let p = m
            .download(&dir, &AtomicBool::new(false), &mut |d, _| last = d)
            .unwrap();
        assert!(p.is_file() && m.is_installed(&dir));
        assert_eq!(last, m.size);
    }
}
