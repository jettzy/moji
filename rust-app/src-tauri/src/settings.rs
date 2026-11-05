//! Настройки приложения в `settings.json` каталога данных.
//!
//! Недостающие поля берутся по умолчанию, поэтому новые настройки не ломают старый файл.
//! Нечитаемый файл не мешает запуску: приложение работает с настройками по умолчанию.

use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::diarize::engine::{DiarizeSettings, Speakers};
use crate::llm::models::{LlmChoice, LlmModel};
use crate::queue::pipeline::PipelineSettings;
use crate::transcribe::models::ModelSpec;
use crate::transcribe::whisper::DeviceMode;

pub const SETTINGS_FILE: &str = "settings.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Модель whisper (`tiny`, `small`, ...), применяется к новым записям.
    pub whisper_model: String,
    /// Язык записей: код ("ru") или `None` для автоопределения.
    pub language: Option<String>,
    pub device: DeviceMode,
    pub diarize: bool,
    /// Число говорящих; `None` — определить автоматически.
    pub speakers: Option<u32>,
    pub diarize_threshold: f32,
    pub llm: LlmChoice,
    /// Подробный журнал: применяется после перезапуска.
    pub debug: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            whisper_model: "small".to_string(),
            language: Some("ru".to_string()),
            device: DeviceMode::Auto,
            // Включена: без неё в диалоге нет разделения по участникам (качество подтверждено в E5).
            diarize: true,
            speakers: None,
            diarize_threshold: DiarizeSettings::default().threshold,
            llm: LlmChoice::default(),
            debug: false,
        }
    }
}

impl Settings {
    /// Проверка значений, пришедших из интерфейса. Текст ошибки показывается пользователю.
    pub fn validate(&self) -> Result<(), String> {
        if ModelSpec::find(&self.whisper_model).is_none() {
            return Err(format!("неизвестная модель whisper: {}", self.whisper_model));
        }
        if self.speakers == Some(0) {
            return Err("число говорящих должно быть не меньше 1".to_string());
        }
        if !(self.diarize_threshold > 0.0 && self.diarize_threshold < 1.0) {
            return Err("порог различения говорящих должен быть между 0 и 1".to_string());
        }
        if self.language.as_deref().is_some_and(str::is_empty) {
            return Err("язык задайте кодом (например, ru) или оставьте автоопределение".to_string());
        }
        self.validate_llm()
    }

    /// Выбор языковой модели: из каталога, из Ollama или свой файл GGUF.
    fn validate_llm(&self) -> Result<(), String> {
        match &self.llm {
            LlmChoice::Catalog(id) if LlmModel::find(id).is_none() => Err(format!("неизвестная модель: {id}")),
            LlmChoice::Ollama(name) if name.trim().is_empty() => Err("имя модели Ollama не задано".to_string()),
            LlmChoice::File(path) => {
                let gguf = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("gguf"));
                if gguf { Ok(()) } else { Err("нужен файл модели в формате GGUF (расширение .gguf)".to_string()) }
            }
            _ => Ok(()),
        }
    }

    /// Свой файл модели существует. Проверяется только при смене выбора: пропавший позже файл
    /// не должен мешать сохранять остальные настройки (об этом скажет ответ на вопрос).
    pub fn check_llm_file(&self) -> Result<(), String> {
        match &self.llm {
            LlmChoice::File(path) if !path.is_file() => Err(format!("файл модели не найден: {}", path.display())),
            _ => Ok(()),
        }
    }

    /// Часть настроек, нужная конвейеру обработки.
    pub fn pipeline(&self) -> PipelineSettings {
        PipelineSettings {
            device: self.device,
            diarize: DiarizeSettings {
                enabled: self.diarize,
                speakers: self.speakers.map_or(Speakers::Auto, Speakers::Exactly),
                threshold: self.diarize_threshold,
            },
        }
    }

    /// Читает файл; нет файла или он испорчен — настройки по умолчанию.
    pub fn load(path: &Path) -> Self {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
                tracing::warn!("settings.json не прочитан, взяты настройки по умолчанию: {e}");
                Self::default()
            }),
            Err(_) => Self::default(),
        }
    }

    /// Атомарная запись: временный файл, затем переименование.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(self).map_err(io::Error::other)?)?;
        fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("settings-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn defaults_are_valid() {
        Settings::default().validate().unwrap();
    }

    #[test]
    fn round_trip_and_missing_fields_use_defaults() {
        let dir = temp("rt");
        let path = dir.join(SETTINGS_FILE);
        assert_eq!(Settings::load(&path), Settings::default(), "нет файла");
        let s = Settings {
            whisper_model: "tiny".into(),
            device: DeviceMode::CpuOnly,
            diarize: true,
            speakers: Some(2),
            llm: LlmChoice::Ollama("gemma4:12b".into()),
            ..Settings::default()
        };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        // Старый файл без новых полей.
        fs::write(&path, r#"{"whisper_model":"tiny"}"#).unwrap();
        let old = Settings::load(&path);
        assert_eq!(old.whisper_model, "tiny");
        assert_eq!(old.device, DeviceMode::Auto);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn llm_choice_is_validated() {
        let dir = temp("llm");
        let gguf = dir.join("my-model.GGUF");
        fs::write(&gguf, b"GGUF").unwrap();
        let other = dir.join("notes.txt");
        fs::write(&other, b"x").unwrap();
        let with = |llm| Settings { llm, ..Settings::default() };
        assert!(with(LlmChoice::File(gguf.clone())).validate().is_ok(), "расширение без учёта регистра");
        assert!(with(LlmChoice::File(other)).validate().unwrap_err().contains("GGUF"));
        // Существование файла проверяется отдельно и только при смене выбора.
        let missing = with(LlmChoice::File(dir.join("нет.gguf")));
        assert!(missing.validate().is_ok());
        assert!(missing.check_llm_file().unwrap_err().contains("не найден"));
        assert!(with(LlmChoice::File(gguf.clone())).check_llm_file().is_ok());
        assert!(with(LlmChoice::Ollama("gemma4:12b".into())).validate().is_ok());
        assert!(with(LlmChoice::Ollama("  ".into())).validate().is_err());
        assert!(with(LlmChoice::Catalog("gemma-4-e4b".into())).validate().is_ok());
        assert!(with(LlmChoice::Catalog("нет".into())).validate().is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn broken_file_gives_defaults() {
        let dir = temp("broken");
        let path = dir.join(SETTINGS_FILE);
        fs::write(&path, "{не json").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn invalid_values_are_rejected() {
        let ok = Settings::default();
        assert!(Settings { whisper_model: "огромная".into(), ..ok.clone() }.validate().is_err());
        assert!(Settings { speakers: Some(0), ..ok.clone() }.validate().is_err());
        assert!(Settings { diarize_threshold: 1.5, ..ok.clone() }.validate().is_err());
        assert!(Settings { language: Some(String::new()), ..ok }.validate().is_err());
    }

    #[test]
    fn pipeline_settings_follow_diarize_options() {
        let s = Settings { diarize: true, speakers: Some(3), ..Settings::default() };
        let p = s.pipeline();
        assert!(p.diarize.enabled);
        assert_eq!(p.diarize.speakers, Speakers::Exactly(3));
        assert_eq!(Settings::default().pipeline().diarize.speakers, Speakers::Auto);
    }
}
