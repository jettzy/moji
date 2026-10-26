//! Модели sherpa-onnx для диаризации: сегментация и эмбеддинги говорящих.
//!
//! Файлы лежат в `<models>/diarize/`. Скачивание, прогресс, отмена и проверка
//! размера и SHA-256 общие с моделями whisper (`transcribe::models::download_file`).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::transcribe::models::{ModelError, download_file};

/// Роль модели в конвейере.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Находит, где кто-то говорит и где смена говорящих.
    Segmentation,
    /// Превращает отрезок речи в вектор, по которому говорящие группируются.
    Embedding,
}

/// Размер и SHA-256 получены HEAD-запросом к Hugging Face (`X-Linked-Size`,
/// `X-Linked-ETag`) 2026-10-26.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiarizeModel {
    pub kind: Kind,
    pub file_name: &'static str,
    pub url: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

/// pyannote segmentation 3.0 в формате sherpa-onnx (лицензия MIT).
pub const SEGMENTATION: DiarizeModel = DiarizeModel {
    kind: Kind::Segmentation,
    file_name: "pyannote-segmentation-3-0.onnx",
    url: "https://huggingface.co/csukuangfj/sherpa-onnx-pyannote-segmentation-3-0/resolve/main/model.onnx",
    size: 5_992_913,
    sha256: "220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079",
};

/// 3D-Speaker CAM++ (китайский и английский, 16 кГц, лицензия Apache-2.0).
/// Эмбеддинги почти не зависят от языка, но качество на русском оценивается вручную (PLAN E5);
/// запасной вариант — `wespeaker_en_voxceleb_resnet34.onnx` в том же репозитории
/// (26 534 365 байт, SHA-256 5ef208a9da1453335308a6b6f4e6dfbd7e183a38b604de0a57664f45d257fe94).
pub const EMBEDDING: DiarizeModel = DiarizeModel {
    kind: Kind::Embedding,
    file_name: "3dspeaker_campplus_zh_en_16k_advanced.onnx",
    url: "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/main/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx",
    size: 28_281_164,
    sha256: "aa3cfc16963a10586a9393f5035d6d6b57e98d358b347f80c2a30bf4f00ceba2",
};

pub const ALL: &[DiarizeModel] = &[SEGMENTATION, EMBEDDING];

impl DiarizeModel {
    pub fn path_in(&self, models_dir: &Path) -> PathBuf {
        models_dir.join("diarize").join(self.file_name)
    }

    /// Файл на месте и нужного размера (сумма проверяется при скачивании).
    pub fn is_installed(&self, models_dir: &Path) -> bool {
        fs::metadata(self.path_in(models_dir)).map(|m| m.len() == self.size).unwrap_or(false)
    }
}

/// Обе модели на месте.
pub fn all_installed(models_dir: &Path) -> bool {
    ALL.iter().all(|m| m.is_installed(models_dir))
}

/// Докачивает недостающие модели. `progress(файл, скачано, всего)`.
/// Возвращает пути (сегментация, эмбеддинги).
pub fn download_missing(
    models_dir: &Path,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(&str, u64, u64),
) -> Result<(PathBuf, PathBuf), ModelError> {
    fs::create_dir_all(models_dir.join("diarize"))?;
    for m in ALL {
        if m.is_installed(models_dir) {
            continue;
        }
        download_file(
            m.url,
            &m.path_in(models_dir),
            m.size,
            m.sha256,
            cancel,
            &mut |done, total| progress(m.file_name, done, total),
        )?;
    }
    Ok((SEGMENTATION.path_in(models_dir), EMBEDDING.path_in(models_dir)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rust-app-diarize-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn table_is_sane() {
        for m in ALL {
            assert_eq!(m.sha256.len(), 64, "{}", m.file_name);
            assert!(m.sha256.chars().all(|c| c.is_ascii_hexdigit()));
            assert!(m.url.starts_with("https://huggingface.co/") && m.url.ends_with(".onnx"));
            assert!(m.file_name.ends_with(".onnx"));
        }
        assert_ne!(SEGMENTATION.file_name, EMBEDDING.file_name);
        assert_eq!(SEGMENTATION.kind, Kind::Segmentation);
        assert_eq!(EMBEDDING.kind, Kind::Embedding);
    }

    #[test]
    fn installed_requires_exact_size() {
        let dir = tmp_dir("inst");
        assert!(!all_installed(&dir));
        fs::create_dir_all(dir.join("diarize")).unwrap();
        fs::write(SEGMENTATION.path_in(&dir), b"short").unwrap();
        assert!(!SEGMENTATION.is_installed(&dir));
        assert!(SEGMENTATION.path_in(&dir).starts_with(dir.join("diarize")));
    }

    /// Реальная загрузка обеих моделей (около 34 МБ). Нужна сеть.
    /// Запуск: `cargo test real_diarize_download -- --ignored`.
    #[test]
    #[ignore]
    fn real_diarize_download() {
        let dir = tmp_dir("real");
        let (seg, emb) =
            download_missing(&dir, &AtomicBool::new(false), &mut |_, _, _| {}).unwrap();
        assert!(seg.is_file() && emb.is_file());
        assert!(all_installed(&dir));
        // Повторный вызов ничего не качает.
        download_missing(&dir, &AtomicBool::new(true), &mut |_, _, _| {}).unwrap();
    }
}
