//! Действия приложения без привязки к Tauri: загрузка записи, список, вопрос, вырезка,
//! текст расшифровки, настройки. Команды Tauri (`commands`) только вызывают эти методы,
//! поэтому всё проверяется обычными тестами.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;

use crate::audio::{self, AudioError};
use crate::llm::answer::{self, Answer};
use crate::export;
use crate::provision;
use crate::llm::general;
use crate::llm::client::{ChatClient, DEFAULT_RETRIES, READING_RETRIES, READING_TIMEOUT, REQUEST_TIMEOUT};
use crate::llm::models::resolve;
use crate::llm::server::{LlamaServer, READY_TIMEOUT, ServerConfig};
use crate::queue::pipeline::Pipeline;
use crate::queue::{AskStage, Event, Processor, Queue, Sink};
use crate::search::embed::{Embedder, EmbeddingIndex, cache_dir};
use crate::search::index::{Hit, SearchIndex};
use crate::settings::Settings;
use crate::storage::{Meta, Status, Storage, StorageError};
use crate::transcribe::whisper::{Device, DeviceMode, Segment, Transcript};

/// Сколько найденных отрезков передаётся в ответ.
const ASK_HITS: usize = 5;
/// Контекст модели: хватает на несколько отрезков и вопрос.
/// Контекст сервера. 16 тыс. токенов вмещают часть расшифровки в 34 тыс. знаков
/// (`llm::general::CHUNK_CHARS`, около получаса речи); с одним слотом это не замедляет работу.
const LLM_CTX: u32 = 16_384;
const CLIP_TIMEOUT: Duration = Duration::from_secs(60);
/// Сколько ждать остановки воркера при закрытии окна.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum ServiceError {
    Storage(StorageError),
    Audio(AudioError),
    Io(std::io::Error),
    /// Готовое сообщение для пользователя.
    Message(String),
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Storage(e) => e.fmt(f),
            Self::Audio(e) => e.fmt(f),
            Self::Io(e) => write!(f, "ошибка файла: {e}"),
            Self::Message(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for ServiceError {}

impl From<StorageError> for ServiceError {
    fn from(e: StorageError) -> Self {
        Self::Storage(e)
    }
}

impl From<AudioError> for ServiceError {
    fn from(e: AudioError) -> Self {
        Self::Audio(e)
    }
}

impl From<std::io::Error> for ServiceError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

fn msg(text: &str) -> ServiceError {
    ServiceError::Message(text.to_string())
}

/// Запись целиком для карточки.
#[derive(Debug, Serialize)]
pub struct Record {
    pub meta: Meta,
    /// `None`, пока расшифровки нет.
    pub transcript: Option<Transcript>,
}

/// Ручная правка говорящих (N2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpeakerEdit {
    /// Говорящий `from` — тот же человек, что `into`.
    Merge { from: u32, into: u32 },
    /// Реплики, середина которых попадает в `[start_ms, end_ms)`, сказал `speaker`.
    /// Номер, равный числу говорящих, добавляет нового.
    Assign { start_ms: u64, end_ms: u64, speaker: u32 },
}

/// Ответ на вопрос и отрезки, на которые он опирается.
#[derive(Debug, Serialize)]
pub struct AskResult {
    #[serde(flatten)]
    pub answer: Answer,
    pub hits: Vec<Hit>,
    /// Устройство, на котором работает языковая модель (если она запускалась).
    pub llm_device: Option<Device>,
    /// Ответ на общий вопрос по всей записи: отрезки в нём — основные моменты.
    pub general: bool,
}


/// Что показать на экране первого запуска.
#[derive(Debug, Serialize)]
pub struct SetupStatus {
    pub components: Vec<provision::Component>,
    /// ffmpeg найден (без него нельзя читать звук; в установщик он войдёт на этапе J).
    pub ffmpeg_found: bool,
    pub llm_options: Vec<LlmOptionDto>,
    pub installing: bool,
}

#[derive(Debug, Serialize)]
pub struct LlmOptionDto {
    pub choice: crate::llm::models::LlmChoice,
    pub title: String,
    pub description: String,
    pub size: u64,
    pub available: bool,
}

/// Повтор скачивания после обрыва связи (состояние `retry`).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RetryDto {
    pub attempt: u32,
    pub attempts: u32,
    /// Через сколько секунд следующая попытка.
    pub wait_s: u64,
}

/// Событие скачивания для интерфейса.
#[derive(Debug, Clone, Serialize)]
pub struct SetupEvent {
    pub id: String,
    /// `start`, `progress`, `retry`, `done`, `error`, `cancelled`.
    pub state: &'static str,
    pub done: u64,
    pub total: u64,
    pub error: Option<String>,
    /// Только для `retry`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry: Option<RetryDto>,
}

impl SetupEvent {
    fn new(id: &str, state: &'static str, done: u64, total: u64, error: Option<String>) -> Self {
        Self { id: id.to_string(), state, done, total, error, retry: None }
    }

    fn retry(id: &str, done: u64, total: u64, info: crate::transcribe::models::RetryInfo) -> Self {
        let retry = RetryDto { attempt: info.attempt, attempts: info.attempts, wait_s: info.wait.as_secs().max(1) };
        Self { retry: Some(retry), ..Self::new(id, "retry", done, total, None) }
    }
}

/// Запущенный llama-server и то, с чем он запущен: смена модели или устройства его перезапускает.
struct Llm {
    key: (crate::llm::models::LlmChoice, DeviceMode),
    server: LlamaServer,
    device: Device,
}

struct Inner {
    storage: Storage,
    settings: Arc<Mutex<Settings>>,
    queue: Mutex<Queue>,
    ffmpeg: Option<PathBuf>,
    ollama_dir: Option<PathBuf>,
    llm: Mutex<Option<Llm>>,
    embedder: Mutex<Option<Embedder>>,
    /// Получатель событий интерфейса (этапы ответа на вопрос).
    sink: Sink,
    /// Флаги отмены идущих ответов по id записи.
    asks: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Идёт скачивание компонентов (экран первого запуска).
    setup_busy: AtomicBool,
    setup_cancel: AtomicBool,
    /// Остановить перенос папки данных.
    move_cancel: AtomicBool,
}

/// Общее состояние приложения. Копия дёшева: внутри `Arc`.
#[derive(Clone)]
pub struct Service(Arc<Inner>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Service {
    /// Рабочая сборка: очередь обрабатывает записи конвейером ffmpeg, whisper, диаризации.
    pub fn new(
        storage: Storage,
        ffmpeg: Option<PathBuf>,
        ollama_dir: Option<PathBuf>,
        sink: Sink,
    ) -> Result<Self, ServiceError> {
        let settings = Arc::new(Mutex::new(Settings::load(&storage.settings_path())));
        let for_pipeline = settings.clone();
        let pipeline = Pipeline::new(
            storage.clone(),
            ffmpeg.clone().unwrap_or_else(|| PathBuf::from(audio::FFMPEG_NAME)),
            move || lock(&for_pipeline).pipeline(),
        );
        Self::with_processor(storage, settings, pipeline, ffmpeg, ollama_dir, sink)
    }

    /// Сборка с чужим обработчиком (в тестах).
    pub fn with_processor(
        storage: Storage,
        settings: Arc<Mutex<Settings>>,
        processor: impl Processor,
        ffmpeg: Option<PathBuf>,
        ollama_dir: Option<PathBuf>,
        sink: Sink,
    ) -> Result<Self, ServiceError> {
        let queue = Queue::start(storage.clone(), processor, sink.clone())?;
        Ok(Self(Arc::new(Inner {
            storage,
            settings,
            queue: Mutex::new(queue),
            ffmpeg,
            ollama_dir,
            llm: Mutex::new(None),
            embedder: Mutex::new(None),
            sink,
            asks: Mutex::new(HashMap::new()),
            setup_busy: AtomicBool::new(false),
            setup_cancel: AtomicBool::new(false),
            move_cancel: AtomicBool::new(false),
        })))
    }

    pub fn storage(&self) -> &Storage {
        &self.0.storage
    }

    // ---- записи ----

    /// Принимает файл: копирует в папку записи и ставит в очередь.
    pub fn upload(&self, path: &Path) -> Result<Meta, ServiceError> {
        if self.0.ffmpeg.is_none() {
            return Err(AudioError::FfmpegNotFound.into());
        }
        if !path.is_file() {
            return Err(ServiceError::Message(format!("файл не найден: {}", path.display())));
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| msg("не удалось прочитать имя файла"))?;
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let settings = lock(&self.0.settings).clone();
        let st = &self.0.storage;
        let meta = st.create(name, &settings.whisper_model, settings.language.as_deref())?;
        let copied = st
            .source_path(&meta.id, ext)
            .map_err(ServiceError::from)
            .and_then(|dest| std::fs::copy(path, dest).map(|_| ()).map_err(Into::into));
        if let Err(e) = copied {
            let _ = st.delete(&meta.id);
            return Err(e);
        }
        lock(&self.0.queue).enqueue(&meta.id)?;
        tracing::info!(id = %meta.id, name, "запись принята");
        Ok(st.read_meta(&meta.id)?)
    }

    pub fn list(&self) -> Result<Vec<Meta>, ServiceError> {
        Ok(self.0.storage.list()?)
    }

    pub fn get(&self, id: &str) -> Result<Record, ServiceError> {
        let meta = self.0.storage.read_meta(id)?;
        let transcript = match self.0.storage.read_transcript(id) {
            Ok(t) => Some(t),
            Err(StorageError::NotFound(_)) => None,
            Err(e) => return Err(e.into()),
        };
        Ok(Record { meta, transcript })
    }

    /// Удаляет запись. Ту, что обрабатывается, сначала нужно отменить.
    pub fn delete(&self, id: &str) -> Result<(), ServiceError> {
        let meta = self.0.storage.read_meta(id)?;
        if meta.status == Status::Processing {
            return Err(msg("Запись сейчас обрабатывается. Сначала отмените обработку."));
        }
        lock(&self.0.queue).cancel(id)?;
        self.0.storage.delete(id)?;
        tracing::info!(%id, "запись удалена");
        Ok(())
    }

    /// Обрабатывает запись заново с текущими настройками: после ошибки или прерывания,
    /// а для готовой — чтобы, например, определить говорящих. Исходный файл должен быть на месте.
    pub fn retry(&self, id: &str) -> Result<(), ServiceError> {
        let st = &self.0.storage;
        let mut meta = st.read_meta(id)?;
        if matches!(meta.status, Status::Queued | Status::Processing) {
            return Err(msg("Запись уже в очереди."));
        }
        if crate::queue::pipeline::find_source(&st.record_dir(id)?).is_none() {
            return Err(msg("Исходный файл записи не найден, добавьте её заново."));
        }
        let settings = lock(&self.0.settings).clone();
        meta.model = settings.whisper_model;
        meta.language = settings.language;
        meta.error = None;
        st.write_meta(&meta)?;
        lock(&self.0.queue).enqueue(id)?;
        tracing::info!(id, "запись поставлена на повторную обработку");
        Ok(())
    }

    pub fn cancel(&self, id: &str) -> Result<(), ServiceError> {
        self.0.storage.read_meta(id)?;
        lock(&self.0.queue).cancel(id)?;
        Ok(())
    }

    /// Очередь по порядку обработки: сначала текущая запись.
    pub fn queue_snapshot(&self) -> Vec<String> {
        lock(&self.0.queue).snapshot()
    }

    // ---- текст ----

    /// Исходный файл записи (для плеера).
    pub fn audio_path(&self, id: &str) -> Result<PathBuf, ServiceError> {
        let dir = self.0.storage.record_dir(id)?;
        crate::queue::pipeline::find_source(&dir).ok_or_else(|| msg("Звук записи не найден."))
    }

    pub fn transcript_txt(&self, id: &str) -> Result<String, ServiceError> {
        let meta = self.0.storage.read_meta(id)?;
        let transcript = self
            .0
            .storage
            .read_transcript(id)
            .map_err(|_| msg("Расшифровки ещё нет."))?;
        Ok(export::to_txt(&meta.name, &transcript, &meta.speaker_names))
    }

    /// История вопросов записи (формат сообщений задаёт интерфейс).
    pub fn chat(&self, id: &str) -> Result<Vec<serde_json::Value>, ServiceError> {
        self.0.storage.read_meta(id)?;
        Ok(self.0.storage.read_chat(id)?)
    }

    /// Сохраняет историю вопросов. Не больше 500 сообщений и 2 МБ; каждое — объект с `role` и текстом.
    pub fn save_chat(&self, id: &str, messages: Vec<serde_json::Value>) -> Result<(), ServiceError> {
        const MAX_MESSAGES: usize = 500;
        const MAX_BYTES: usize = 2 * 1024 * 1024;
        self.0.storage.read_meta(id)?;
        let valid = |m: &serde_json::Value| {
            matches!(m.get("role").and_then(|r| r.as_str()), Some("user" | "bot")) && m.get("text").is_some_and(|t| t.is_string())
        };
        if messages.len() > MAX_MESSAGES || !messages.iter().all(valid) {
            return Err(msg("История вопросов в неверном формате."));
        }
        if serde_json::to_vec(&messages).map_or(true, |b| b.len() > MAX_BYTES) {
            return Err(msg("История вопросов слишком большая."));
        }
        Ok(self.0.storage.write_chat(id, &messages)?)
    }

    /// Переименовывает запись. Имя очищается от лишних пробелов; пустое и длиннее 200 знаков отклоняется.
    pub fn rename(&self, id: &str, name: &str) -> Result<Meta, ServiceError> {
        const MAX_LEN: usize = 200;
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        if name.is_empty() {
            return Err(msg("Название не может быть пустым."));
        }
        if name.chars().count() > MAX_LEN {
            return Err(msg("Название слишком длинное: не больше 200 знаков."));
        }
        let mut meta = self.0.storage.read_meta(id)?;
        meta.name = name;
        self.0.storage.write_meta(&meta)?;
        Ok(meta)
    }

    /// Сохраняет имена говорящих (`names[i]` — для говорящего `i`). Пустые хвосты отбрасываются.
    pub fn set_speaker_names(&self, id: &str, names: Vec<String>) -> Result<Meta, ServiceError> {
        const MAX_NAMES: usize = 64;
        const MAX_LEN: usize = 60;
        if names.len() > MAX_NAMES {
            return Err(msg("Слишком много говорящих."));
        }
        let mut names: Vec<String> = names
            .iter()
            .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_LEN).collect())
            .collect();
        while names.last().is_some_and(String::is_empty) {
            names.pop();
        }
        let mut meta = self.0.storage.read_meta(id)?;
        meta.speaker_names = names;
        self.0.storage.write_meta(&meta)?;
        Ok(meta)
    }

    /// Правит разметку говорящих вручную, без повторной обработки (N2): объединяет двух
    /// говорящих в одного или отдаёт отрезок другому. Номера после правки идут по порядку
    /// появления, имена переезжают вместе с говорящими.
    pub fn edit_speakers(&self, id: &str, edit: SpeakerEdit) -> Result<Record, ServiceError> {
        let mut meta = self.0.storage.read_meta(id)?;
        if meta.status != Status::Done {
            return Err(msg("Запись ещё не расшифрована."));
        }
        let mut transcript = self.0.storage.read_transcript(id)?;
        let count = transcript.segments.iter().filter_map(|s| s.speaker).max().map_or(0, |m| m + 1);
        let mut names = meta.speaker_names.clone();
        match edit {
            SpeakerEdit::Merge { from, into } => {
                if from == into || from >= count || into >= count {
                    return Err(msg("Таких говорящих в записи нет."));
                }
                // Имя, которое дали только одному из двоих, остаётся у объединённого.
                let name = |i: u32| names.get(i as usize).filter(|n| !n.is_empty()).cloned();
                if let (None, Some(n)) = (name(into), name(from)) {
                    names.resize(names.len().max(into as usize + 1), String::new());
                    names[into as usize] = n;
                }
                for s in &mut transcript.segments {
                    if s.speaker == Some(from) {
                        s.speaker = Some(into);
                    }
                }
            }
            SpeakerEdit::Assign { start_ms, end_ms, speaker } => {
                // `speaker == count` — новый говорящий, которого разметка не нашла.
                if speaker > count {
                    return Err(msg("Таких говорящих в записи нет."));
                }
                let mut changed = 0;
                for s in &mut transcript.segments {
                    let mid = (s.start_ms + s.end_ms) / 2;
                    if mid >= start_ms && mid < end_ms {
                        s.speaker = Some(speaker);
                        changed += 1;
                    }
                }
                if changed == 0 {
                    return Err(msg("В этом месте записи нет реплик."));
                }
            }
        }
        let (n, names) = crate::diarize::engine::renumber(&mut transcript.segments, &names);
        self.0.storage.write_transcript(id, &transcript)?;
        meta.speakers = Some(n);
        meta.speaker_names = names;
        self.0.storage.write_meta(&meta)?;
        tracing::info!(id, speakers = n, "говорящие исправлены вручную");
        Ok(Record { meta, transcript: Some(transcript) })
    }

    /// Определяет говорящих заново по готовой расшифровке, не расшифровывая запись (N2).
    /// `speakers` — точное число, если пользователь его знает; без него — автоматически.
    /// Ручные правки и имена при этом сбрасываются.
    pub fn rediarize(&self, id: &str, speakers: Option<u32>) -> Result<Record, ServiceError> {
        use crate::diarize::engine::{Speakers, label_speakers};
        if speakers.is_some_and(|n| !(1..=20).contains(&n)) {
            return Err(msg("Число говорящих должно быть от 1 до 20."));
        }
        let mut meta = self.0.storage.read_meta(id)?;
        if meta.status != Status::Done {
            return Err(msg("Запись ещё не расшифрована."));
        }
        let ffmpeg = self.0.ffmpeg.as_deref().ok_or(AudioError::FfmpegNotFound)?;
        let source = crate::queue::pipeline::find_source(&self.0.storage.record_dir(id)?)
            .ok_or_else(|| msg("Исходный файл записи не найден, добавьте её заново."))?;
        let models = self.0.storage.models_dir();
        if !crate::diarize::models::all_installed(&models) {
            crate::diarize::models::download_missing(&models, &AtomicBool::new(false), &mut |_, _, _| {})
                .map_err(|e| ServiceError::Message(format!("Не удалось скачать модели определения говорящих: {e}")))?;
        }
        let samples = audio::decode(ffmpeg, &source, std::time::Duration::from_secs(30 * 60))?;
        let mut diarize = lock(&self.0.settings).pipeline().diarize;
        diarize.enabled = true;
        diarize.speakers = speakers.map_or(Speakers::Auto, Speakers::Exactly);
        let mut transcript = self.0.storage.read_transcript(id)?;
        for s in &mut transcript.segments {
            s.speaker = None;
        }
        let found = label_speakers(diarize, &models, &samples, &mut transcript)
            .map_err(|e| ServiceError::Message(format!("Не удалось определить говорящих: {e}.")))?;
        self.0.storage.write_transcript(id, &transcript)?;
        meta.speakers = found;
        meta.speaker_names.clear();
        self.0.storage.write_meta(&meta)?;
        tracing::info!(id, speakers = ?found, "говорящие определены заново");
        Ok(Record { meta, transcript: Some(transcript) })
    }

    /// Сохраняет расшифровку в файл `dest` в формате `txt` или `srt`.
    pub fn export_transcript(&self, id: &str, format: &str, dest: &Path) -> Result<(), ServiceError> {
        let format = export::Format::parse(format).ok_or_else(|| msg("Формат должен быть txt или srt."))?;
        let meta = self.0.storage.read_meta(id)?;
        let transcript = self
            .0
            .storage
            .read_transcript(id)
            .map_err(|_| msg("Расшифровки ещё нет."))?;
        let body = match format {
            export::Format::Txt => export::to_txt(&meta.name, &transcript, &meta.speaker_names),
            export::Format::Srt => export::to_srt(&transcript, &meta.speaker_names),
        };
        // Записываем во временный файл и переименовываем: обрыв не оставит половину файла.
        let tmp = dest.with_extension("tmp-export");
        std::fs::write(&tmp, body)?;
        std::fs::rename(&tmp, dest).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
        Ok(())
    }

    // ---- аудио ----

    /// Вырезает отрезок записи в файл. Без `dest` файл кладётся в `clips/` папки записи.
    /// `format`: `wav` или `mp3`. Возвращает путь к файлу.
    pub fn clip(
        &self,
        id: &str,
        start_ms: u64,
        end_ms: u64,
        format: &str,
        dest: Option<&Path>,
    ) -> Result<PathBuf, ServiceError> {
        let ffmpeg = self.0.ffmpeg.as_deref().ok_or(AudioError::FfmpegNotFound)?;
        let dir = self.0.storage.record_dir(id)?;
        let source = crate::queue::pipeline::find_source(&dir)
            .ok_or_else(|| msg("Исходный файл записи не найден."))?;
        let out = match dest {
            Some(p) => p.to_path_buf(),
            None => {
                let clips = dir.join("clips");
                std::fs::create_dir_all(&clips)?;
                let ext = format.to_ascii_lowercase();
                clips.join(format!("{start_ms}-{end_ms}.{ext}"))
            }
        };
        audio::clip(
            ffmpeg,
            &source,
            start_ms as f64 / 1000.0,
            end_ms as f64 / 1000.0,
            &out,
            CLIP_TIMEOUT,
        )?;
        Ok(out)
    }

    // ---- настройки ----

    pub fn get_settings(&self) -> Settings {
        lock(&self.0.settings).clone()
    }

    /// Проверяет и сохраняет настройки. Применяются к следующей записи и следующему вопросу.
    pub fn set_settings(&self, new: Settings) -> Result<Settings, ServiceError> {
        new.validate().map_err(ServiceError::Message)?;
        if lock(&self.0.settings).llm != new.llm {
            new.check_llm_file().map_err(ServiceError::Message)?;
        }
        new.save(&self.0.storage.settings_path())?;
        *lock(&self.0.settings) = new.clone();
        tracing::info!("настройки сохранены");
        Ok(new)
    }


    // ---- первый запуск ----

    pub fn setup_status(&self) -> SetupStatus {
        let settings = lock(&self.0.settings).clone();
        let ctx = provision::Context {
            storage: &self.0.storage,
            settings: &settings,
            ollama_dir: self.0.ollama_dir.as_deref(),
        };
        SetupStatus {
            components: provision::components(&ctx),
            ffmpeg_found: self.0.ffmpeg.is_some(),
            llm_options: provision::llm_options(&ctx)
                .into_iter()
                .map(|o| LlmOptionDto {
                    choice: o.choice,
                    title: o.title,
                    description: o.description,
                    size: o.size,
                    available: o.available,
                })
                .collect(),
            installing: self.0.setup_busy.load(Ordering::SeqCst),
        }
    }

    /// Скачивает выбранные компоненты по очереди. Уже установленные пропускаются.
    /// Остановка по первой ошибке, остальные можно запустить снова: скачивание докачивается.
    pub fn setup_install(
        &self,
        ids: &[String],
        on_event: Arc<dyn Fn(SetupEvent) + Send + Sync>,
    ) -> Result<(), ServiceError> {
        if self.0.setup_busy.swap(true, Ordering::SeqCst) {
            return Err(msg("Скачивание уже идёт."));
        }
        self.0.setup_cancel.store(false, Ordering::SeqCst);
        let result = self.setup_install_inner(ids, on_event);
        crate::transcribe::models::set_retry_hook(None);
        self.0.setup_busy.store(false, Ordering::SeqCst);
        result
    }

    fn setup_install_inner(
        &self,
        ids: &[String],
        on_event: Arc<dyn Fn(SetupEvent) + Send + Sync>,
    ) -> Result<(), ServiceError> {
        use std::cell::{Cell, RefCell};
        use std::rc::Rc;
        // Что скачивается сейчас и сколько уже скачано: нужно событию «связь прервалась».
        let current: Rc<RefCell<String>> = Rc::default();
        let position: Rc<Cell<(u64, u64)>> = Rc::default();
        {
            let (emit, current, position) = (on_event.clone(), current.clone(), position.clone());
            crate::transcribe::models::set_retry_hook(Some(Rc::new(move |info| {
                let (done, total) = position.get();
                emit(SetupEvent::retry(&current.borrow(), done, total, info));
            })));
        }
        let settings = lock(&self.0.settings).clone();
        let ctx = provision::Context {
            storage: &self.0.storage,
            settings: &settings,
            ollama_dir: self.0.ollama_dir.as_deref(),
        };
        // Порядок задаём мы, а не интерфейс: сначала нужное для расшифровки.
        // `whisper` без имени — модель из настроек.
        let mut ids: Vec<String> = ids
            .iter()
            .map(|id| if id == provision::WHISPER { provision::whisper_id(&settings.whisper_model) } else { id.clone() })
            .collect();
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        // Внутри одного вида порядок как у пользователя (выбранная модель Whisper в списке первая).
        ids.sort_by_key(|id| provision::order_key(id));
        for id in ids.iter().map(String::as_str) {
            let comp = provision::components(&ctx).into_iter().find(|c| c.id == id);
            if comp.as_ref().is_none_or(|c| c.installed) {
                on_event(SetupEvent::new(id, "done", 0, 0, None));
                continue;
            }
            let total = comp.map_or(0, |c| c.size);
            *current.borrow_mut() = id.to_string();
            position.set((0, total));
            on_event(SetupEvent::new(id, "start", 0, total, None));
            let started = std::time::Instant::now();
            let mut last = 0u64;
            let result = provision::install_component(id, &ctx, &self.0.setup_cancel, &mut |done, t| {
                last = done;
                position.set((done, if t > 0 { t } else { total }));
                on_event(SetupEvent::new(id, "progress", done, if t > 0 { t } else { total }, None));
            });
            match result {
                Ok(()) => {
                    tracing::info!(component = id, secs = started.elapsed().as_secs(), "компонент установлен");
                    on_event(SetupEvent::new(id, "done", last, total, None));
                }
                Err(e) if self.0.setup_cancel.load(Ordering::SeqCst) => {
                    tracing::info!(component = id, "скачивание отменено: {e}");
                    on_event(SetupEvent::new(id, "cancelled", last, total, None));
                    return Ok(());
                }
                Err(e) => {
                    tracing::warn!(component = id, "не удалось установить: {e}");
                    on_event(SetupEvent::new(id, "error", last, total, Some(e)));
                }
            }
        }
        Ok(())
    }

    pub fn setup_cancel(&self) {
        self.0.setup_cancel.store(true, Ordering::SeqCst);
    }

    // ---- вопросы ----

    /// Отвечает на вопрос по записи: гибридный поиск, затем языковая модель.
    /// Если модель недоступна, ответ собирается из найденных фраз (`llm_error` объясняет почему).
    /// Ход ответа виден по событиям `ask_stage`; `cancel_ask` останавливает его между этапами.
    pub fn ask(&self, id: &str, question: &str) -> Result<AskResult, ServiceError> {
        let flag = Arc::new(AtomicBool::new(false));
        // Новый вопрос по той же записи отменяет прежний, который ещё не закончился.
        if let Some(old) = lock(&self.0.asks).insert(id.to_string(), flag.clone()) {
            old.store(true, Ordering::SeqCst);
        }
        let result = self.ask_inner(id, question, &flag);
        let mut asks = lock(&self.0.asks);
        if asks.get(id).is_some_and(|f| Arc::ptr_eq(f, &flag)) {
            asks.remove(id);
        }
        result
    }

    /// Останавливает ответ на вопрос по записи. Текущий запрос к модели дорабатывает до конца,
    /// но следующие шаги (проход по частям записи, смысловая часть ответа) не выполняются.
    pub fn cancel_ask(&self, id: &str) {
        if let Some(flag) = lock(&self.0.asks).get(id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    fn stage(&self, id: &str, stage: AskStage) {
        (self.0.sink)(Event::Ask { id: id.to_string(), stage, part: None });
    }

    fn ask_inner(&self, id: &str, question: &str, cancel: &AtomicBool) -> Result<AskResult, ServiceError> {
        let stopped = || cancel.load(Ordering::SeqCst);
        let cancelled = || msg("Ответ остановлен.");
        let question = question.trim();
        if question.is_empty() {
            return Err(msg("Введите вопрос."));
        }
        let meta = self.0.storage.read_meta(id)?;
        if meta.status != Status::Done {
            return Err(msg("Запись ещё не расшифрована."));
        }
        let transcript = self.0.storage.read_transcript(id)?;
        let record_dir = self.0.storage.record_dir(id)?;

        let segments = transcript.segments;
        // Общий вопрос («О чём запись?») по фразам не найти: ему нужна вся расшифровка.
        let general = general::is_general(question);
        let hits = if general {
            Vec::new()
        } else {
            self.stage(id, AskStage::Searching);
            self.search_hits(&record_dir, &segments, question, &meta.speaker_names)
        };
        if stopped() {
            return Err(cancelled());
        }

        let (client, llm_device, llm_error) = match self.ensure_llm(&|| self.stage(id, AskStage::StartingModel)) {
            Ok((url, device)) => {
                // Чтение записи целиком занимает минуты: для него отдельный, длинный тайм-аут.
                let reading = general || hits.is_empty();
                let client = if reading {
                    ChatClient::new(&url, READING_TIMEOUT, READING_RETRIES)
                } else {
                    ChatClient::new(&url, REQUEST_TIMEOUT, DEFAULT_RETRIES)
                };
                (Some(client), Some(device), None)
            }
            Err(e) => (None, None, Some(e)),
        };
        if stopped() {
            return Err(cancelled());
        }

        if hits.is_empty() {
            // Ничего не нашли по словам или вопрос общий: читаем запись целиком.
            self.stage(id, AskStage::Reading);
            let on_part = |i: usize, n: usize| {
                (self.0.sink)(Event::Ask { id: id.to_string(), stage: AskStage::Reading, part: Some((i, n)) });
            };
            return self.ask_whole(question, &segments, client.as_ref(), llm_device, llm_error, &stopped, &on_part);
        }
        self.stage(id, AskStage::Answering);
        let mut answer = answer::answer(question, &hits, client.as_ref(), &meta.speaker_names);
        if stopped() {
            return Err(cancelled());
        }
        if answer.llm_error.is_none() {
            answer.llm_error = llm_error;
        }
        Ok(AskResult { answer, hits, llm_device, general: false })
    }

    /// Гибридный поиск по записи (эмбеддинги строятся при первом вопросе и сохраняются).
    fn search_hits(&self, record_dir: &Path, segments: &[Segment], question: &str, speaker_names: &[String]) -> Vec<Hit> {
        let mut index = SearchIndex::new(segments.to_vec());
        let mut embedder = lock(&self.0.embedder);
        if embedder.is_none() {
            match Embedder::new(&cache_dir(&self.0.storage.models_dir())) {
                Ok(e) => *embedder = Some(e),
                Err(e) => tracing::warn!("смысловой поиск недоступен, ищем по словам: {e}"),
            }
        }
        let stored = EmbeddingIndex::load(record_dir).ok().flatten();
        let built = match (stored, embedder.as_mut()) {
            (Some(i), _) => Some(i),
            (None, Some(e)) => index.build_embeddings(e).ok().inspect(|i| {
                if let Err(err) = i.save(record_dir) {
                    tracing::warn!("индекс эмбеддингов не сохранён: {err}");
                }
            }),
            (None, None) => None,
        };
        index = index.with_embeddings(built);
        // Имена, заданные пользователем, тоже выбирают говорящего: «что сказал Иван».
        // Имя из нескольких слов («Анна Ким») ищется по каждому слову: в вопросе пишут одно.
        let names: HashMap<String, u32> = speaker_names
            .iter()
            .enumerate()
            .flat_map(|(i, n)| n.split_whitespace().map(move |w| (w.to_lowercase(), i as u32)))
            .filter(|(w, _)| w.chars().count() >= 3)
            .collect();
        index.search(question, ASK_HITS, embedder.as_mut(), &names)
    }

    /// Ответ по всей расшифровке. Без модели или при её сбое показывается план записи.
    fn ask_whole(
        &self,
        question: &str,
        segments: &[Segment],
        client: Option<&ChatClient>,
        llm_device: Option<Device>,
        llm_error: Option<String>,
        stopped: &dyn Fn() -> bool,
        on_part: &dyn Fn(usize, usize),
    ) -> Result<AskResult, ServiceError> {
        let mut error = llm_error;
        if let Some(client) = client {
            match general::answer_general(question, segments, client, stopped, on_part) {
                Ok(text) if !text.trim().is_empty() => {
                    let (text, hits) = general::parse_answer(&text, segments);
                    let answer = Answer { text, source: answer::Source::Llm, llm_error: None };
                    return Ok(AskResult { answer, hits, llm_device, general: true });
                }
                Ok(_) => error = Some("языковая модель вернула пустой ответ".to_string()),
                Err(crate::llm::client::ClientError::Cancelled) => {
                    // Модель ещё читает запись: останавливаем её, чтобы освободить видеокарту.
                    self.stop_llm();
                    return Err(msg("Ответ остановлен."));
                }
                Err(e) => error = Some(e.to_string()),
            }
        }
        let (text, hits) = general::outline(segments);
        let note = error.unwrap_or_default();
        let note = if note.is_empty() { None } else { Some(note) };
        let text = if hits.is_empty() { text } else { format!("Ответить по всей записи без языковой модели нельзя. Вот отрывки из разных мест записи:
{text}") };
        Ok(AskResult {
            answer: Answer { text, source: answer::Source::Extractive, llm_error: note },
            hits,
            llm_device,
            general: true,
        })
    }

    /// Запускает llama-server, если он ещё не запущен с текущими настройками.
    /// Возвращает адрес и устройство или текст, почему модель недоступна.
    fn ensure_llm(&self, on_start: &dyn Fn()) -> Result<(String, Device), String> {
        let settings = lock(&self.0.settings).clone();
        let key = (settings.llm.clone(), settings.device);
        let mut slot = lock(&self.0.llm);
        if let Some(llm) = slot.as_mut() {
            if llm.key == key && llm.server.is_running() {
                return Ok((llm.server.base_url(), llm.device));
            }
        }
        // Смена модели или упавший процесс: старый сервер останавливается до запуска нового.
        *slot = None;
        on_start();

        let model = resolve(&settings.llm, &self.0.storage.models_dir(), self.0.ollama_dir.as_deref())
            .map_err(|e| format!("языковая модель не готова: {e}"))?;
        let cfg = ServerConfig {
            model,
            ctx_size: LLM_CTX,
            log_dir: self.0.storage.root().to_path_buf(),
            cuda_dir: Some(self.0.storage.cuda_dir()),
        };
        let (server, build) = LlamaServer::start_by_device(
            &self.0.storage.llama_dir(),
            settings.device,
            &cfg,
            READY_TIMEOUT,
        )
        .map_err(|e| format!("языковая модель не запустилась: {e}"))?;
        tracing::info!(?build, "llama-server запущен");
        let device = match build {
            crate::llm::server::Build::Cuda => Device::Gpu,
            crate::llm::server::Build::Cpu => Device::Cpu,
        };
        let url = server.base_url();
        *slot = Some(Llm { key, server, device });
        Ok((url, device))
    }

    // ---- хранилище ----

    /// Сколько места занято и чем; сколько свободно на диске.
    pub fn storage_usage(&self) -> crate::data::Usage {
        let settings = lock(&self.0.settings).clone();
        let root = self.0.storage.root();
        crate::data::usage(root, &settings, crate::gpu_runtime::loaded(), provision::free_space(root))
    }

    /// Занята ли очередь или скачивание: пока это так, модели и папку данных трогать нельзя.
    fn busy_reason(&self) -> Option<&'static str> {
        if !lock(&self.0.queue).snapshot().is_empty() {
            Some("Идёт обработка записей. Дождитесь окончания или остановите её.")
        } else if self.0.setup_busy.load(Ordering::SeqCst) {
            Some("Идёт скачивание или перенос данных. Дождитесь окончания.")
        } else {
            None
        }
    }

    /// Освобождает файлы, которые держат модель и поиск, чтобы их можно было удалить или перенести.
    fn release_models(&self) {
        self.stop_llm();
        *lock(&self.0.embedder) = None;
    }

    /// Удаляет модель или компонент из раздела «Хранилище». Возвращает освобождённое место.
    pub fn delete_storage_item(&self, id: &str) -> Result<u64, ServiceError> {
        if let Some(why) = self.busy_reason() {
            return Err(msg(why));
        }
        self.release_models();
        let freed = crate::data::delete_item(self.0.storage.root(), id, crate::gpu_runtime::loaded()).map_err(ServiceError::Message)?;
        tracing::info!(id, freed, "удалено из хранилища");
        Ok(freed)
    }

    /// Переносит папку данных. После успеха приложение нужно перезапустить: оно ещё смотрит на старое место.
    pub fn relocate_data(
        &self,
        dest: &Path,
        default_root: &Path,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<crate::data::MoveReport, ServiceError> {
        if let Some(why) = self.busy_reason() {
            return Err(msg(why));
        }
        if self.0.setup_busy.swap(true, Ordering::SeqCst) {
            return Err(msg("Идёт скачивание или перенос данных. Дождитесь окончания."));
        }
        self.0.move_cancel.store(false, Ordering::SeqCst);
        self.release_models();
        let root = self.0.storage.root().to_path_buf();
        let free = provision::free_space(dest);
        let result = crate::data::move_data(&root, dest, default_root, free, &self.0.move_cancel, progress);
        self.0.setup_busy.store(false, Ordering::SeqCst);
        result.map_err(ServiceError::Message)
    }

    pub fn cancel_move(&self) {
        self.0.move_cancel.store(true, Ordering::SeqCst);
    }

    /// Останавливает llama-server (закрытие окна, смена настроек).
    pub fn stop_llm(&self) {
        *lock(&self.0.llm) = None;
    }

    /// Закрытие окна: отменяет текущую запись (статус «прервано»), останавливает очередь и
    /// llama-server. Ждёт воркер не дольше `SHUTDOWN_WAIT`.
    pub fn shutdown(&self) {
        if !lock(&self.0.queue).shutdown_within(SHUTDOWN_WAIT) {
            tracing::warn!("обработка не остановилась за {SHUTDOWN_WAIT:?}, запись помечена прерванной");
        }
        self.stop_llm();
        tracing::info!("приложение остановлено");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::{JobError, ProgressFn};
    use crate::transcribe::whisper::Segment;
    use std::sync::atomic::AtomicBool;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("service-test-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Обработчик: пишет готовую расшифровку или ждёт отмены (для имени `block`).
    struct Fake {
        storage: Storage,
    }
    impl Processor for Fake {
        fn process(
        &mut self,
        meta: &Meta,
        cancel: &Arc<AtomicBool>,
        _progress: &ProgressFn,
    ) -> Result<(), JobError> {
            if meta.name.starts_with("block") {
                while !cancel.load(std::sync::atomic::Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                return Err(JobError::Cancelled);
            }
            let t = transcript();
            self.storage.write_transcript(&meta.id, &t).map_err(|e| JobError::Failed(e.to_string()))
        }
    }

    fn seg(start_ms: u64, end_ms: u64, text: &str, speaker: Option<u32>) -> Segment {
        Segment { start_ms, end_ms, text: text.into(), speaker }
    }

    fn transcript() -> Transcript {
        Transcript {
            language: Some("ru".into()),
            segments: vec![
                seg(0, 5_000, "Сегодня обсудим бюджет проекта.", Some(0)),
                seg(65_000, 70_000, "Дедлайн перенесли на пятницу.", Some(1)),
            ],
        }
    }

    fn service(dir: &TempDir, ffmpeg: Option<PathBuf>) -> Service {
        let st = Storage::open(&dir.0).unwrap();
        Service::with_processor(
            st.clone(),
            Arc::new(Mutex::new(Settings::default())),
            Fake { storage: st },
            ffmpeg,
            None,
            crate::queue::no_events(),
        )
        .unwrap()
    }

    fn wait_status(svc: &Service, id: &str, want: Status) {
        for _ in 0..400 {
            if svc.storage().read_meta(id).unwrap().status == want {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("запись {id} не стала {want:?}");
    }

    fn input_file(dir: &TempDir, name: &str) -> PathBuf {
        let p = dir.0.join(name);
        std::fs::write(&p, b"audio").unwrap();
        p
    }

    #[test]
    fn retry_reprocesses_with_current_settings() {
        let dir = TempDir::new("retry");
        let svc = service(&dir, Some("ffmpeg".into()));
        let file = input_file(&dir, "a.m4a");
        let meta = svc.upload(&file).unwrap();
        wait_status(&svc, &meta.id, Status::Done);

        let mut s = svc.get_settings();
        s.whisper_model = "medium".into();
        svc.set_settings(s).unwrap();
        svc.retry(&meta.id).unwrap();
        wait_status(&svc, &meta.id, Status::Done);
        assert_eq!(svc.get(&meta.id).unwrap().meta.model, "medium");
    }

    #[test]
    fn retry_refuses_missing_source_and_unknown_record() {
        let dir = TempDir::new("retry-bad");
        let svc = service(&dir, Some("ffmpeg".into()));
        let file = input_file(&dir, "a.m4a");
        let meta = svc.upload(&file).unwrap();
        wait_status(&svc, &meta.id, Status::Done);
        std::fs::remove_file(svc.storage().source_path(&meta.id, "m4a").unwrap()).unwrap();
        assert!(svc.retry(&meta.id).unwrap_err().to_string().contains("Исходный файл"));
        assert!(svc.retry("нет-такой").is_err());
    }

    #[test]
    fn upload_copies_source_and_queue_finishes_it() {
        let dir = TempDir::new("upload");
        let svc = service(&dir, Some("ffmpeg".into()));
        let file = input_file(&dir, "Встреча.M4A");
        let meta = svc.upload(&file).unwrap();
        assert_eq!(meta.name, "Встреча.M4A");
        assert_eq!(meta.model, "small");
        assert_eq!(meta.language.as_deref(), Some("ru"));
        let source = svc.storage().source_path(&meta.id, "m4a").unwrap();
        assert_eq!(std::fs::read(source).unwrap(), b"audio");
        wait_status(&svc, &meta.id, Status::Done);
        let rec = svc.get(&meta.id).unwrap();
        assert_eq!(rec.transcript.unwrap().segments.len(), 2);
        assert_eq!(svc.list().unwrap().len(), 1);
    }

    #[test]
    fn upload_without_ffmpeg_or_file_is_refused_and_leaves_nothing() {
        let dir = TempDir::new("upload-bad");
        let file = input_file(&dir, "a.wav");
        let no_ffmpeg = service(&dir, None);
        assert!(no_ffmpeg.upload(&file).unwrap_err().to_string().contains("ffmpeg не найден"));
        let svc = service(&dir, Some("ffmpeg".into()));
        assert!(svc.upload(&dir.0.join("нет.wav")).unwrap_err().to_string().contains("не найден"));
        assert!(svc.list().unwrap().is_empty());
    }

    #[test]
    fn delete_refuses_processing_and_removes_finished() {
        let dir = TempDir::new("delete");
        let svc = service(&dir, Some("ffmpeg".into()));
        let busy = svc.upload(&input_file(&dir, "block.wav")).unwrap();
        wait_status(&svc, &busy.id, Status::Processing);
        let err = svc.delete(&busy.id).unwrap_err().to_string();
        assert!(err.contains("обрабатывается"), "{err}");
        svc.cancel(&busy.id).unwrap();
        wait_status(&svc, &busy.id, Status::Interrupted);
        svc.delete(&busy.id).unwrap();
        assert!(svc.get(&busy.id).is_err());
    }

    #[test]
    fn transcript_text_has_times_and_speakers() {
        let dir = TempDir::new("txt");
        let svc = service(&dir, Some("ffmpeg".into()));
        let meta = svc.upload(&input_file(&dir, "a.wav")).unwrap();
        wait_status(&svc, &meta.id, Status::Done);
        let txt = svc.transcript_txt(&meta.id).unwrap();
        assert_eq!(
            txt,
            "a.wav\n\n[0:00] Говорящий 1: Сегодня обсудим бюджет проекта.\n\
             [1:05] Говорящий 2: Дедлайн перенесли на пятницу.\n"
        );
        assert!(svc.transcript_txt("нет-такой").is_err());
    }

    #[test]
    fn export_writes_srt_and_txt_and_rejects_bad_format() {
        let dir = TempDir::new("export");
        let svc = service(&dir, Some("ffmpeg".into()));
        let meta = svc.upload(&input_file(&dir, "a.wav")).unwrap();
        wait_status(&svc, &meta.id, Status::Done);
        let srt = dir.0.join("out.srt");
        svc.export_transcript(&meta.id, "srt", &srt).unwrap();
        let body = std::fs::read_to_string(&srt).unwrap();
        assert!(body.starts_with("1
00:00:00,000 --> 00:00:05,000
"), "{body}");
        let txt = dir.0.join("out.txt");
        svc.export_transcript(&meta.id, "TXT", &txt).unwrap();
        assert!(std::fs::read_to_string(&txt).unwrap().starts_with("a.wav

[0:00]"));
        assert!(svc.export_transcript(&meta.id, "doc", &dir.0.join("x")).is_err());
        assert!(!dir.0.join("out.tmp-export").exists());
    }

    #[test]
    fn chat_is_saved_validated_and_removed_with_record() {
        let dir = TempDir::new("chat");
        let svc = service(&dir, Some("ffmpeg".into()));
        let meta = svc.upload(&input_file(&dir, "a.wav")).unwrap();
        wait_status(&svc, &meta.id, Status::Done);
        assert!(svc.chat(&meta.id).unwrap().is_empty());
        let msgs = vec![serde_json::json!({"role": "user", "text": "Что решили?"}), serde_json::json!({"role": "bot", "text": "Срок.", "hits": []})];
        svc.save_chat(&meta.id, msgs.clone()).unwrap();
        assert_eq!(svc.chat(&meta.id).unwrap(), msgs);
        assert!(svc.save_chat(&meta.id, vec![serde_json::json!({"role": "admin", "text": "x"})]).is_err());
        assert!(svc.save_chat(&meta.id, vec![serde_json::json!({"role": "user"})]).is_err());
        assert!(svc.save_chat(&meta.id, vec![serde_json::json!({"role": "user", "text": "x"}); 501]).is_err());
        assert!(svc.save_chat("нет-такой", vec![]).is_err());
        assert_eq!(svc.chat(&meta.id).unwrap(), msgs, "отклонённое не затёрло историю");
        svc.delete(&meta.id).unwrap();
        assert!(svc.chat(&meta.id).is_err());
    }

    #[test]
    fn rename_trims_validates_and_persists() {
        let dir = TempDir::new("rename");
        let svc = service(&dir, Some("ffmpeg".into()));
        let meta = svc.upload(&input_file(&dir, "a.wav")).unwrap();
        wait_status(&svc, &meta.id, Status::Done);
        let renamed = svc.rename(&meta.id, "  Планёрка 
 26 октября ").unwrap();
        assert_eq!(renamed.name, "Планёрка 26 октября");
        assert_eq!(svc.get(&meta.id).unwrap().meta.name, "Планёрка 26 октября");
        assert!(svc.rename(&meta.id, "   ").unwrap_err().to_string().contains("пустым"));
        assert!(svc.rename(&meta.id, &"я".repeat(201)).unwrap_err().to_string().contains("длинное"));
        assert!(svc.rename("нет-такой", "x").is_err());
        assert_eq!(svc.get(&meta.id).unwrap().meta.name, "Планёрка 26 октября");
    }

    #[test]
    fn speaker_names_are_saved_trimmed_and_used_in_export() {
        let dir = TempDir::new("names");
        let svc = service(&dir, Some("ffmpeg".into()));
        let meta = svc.upload(&input_file(&dir, "a.wav")).unwrap();
        wait_status(&svc, &meta.id, Status::Done);
        let saved = svc.set_speaker_names(&meta.id, vec!["  Анна   Ким ".into(), "".into(), " ".into()]).unwrap();
        assert_eq!(saved.speaker_names, vec!["Анна Ким"]);
        assert_eq!(svc.get(&meta.id).unwrap().meta.speaker_names, vec!["Анна Ким"]);
        let txt = svc.transcript_txt(&meta.id).unwrap();
        assert!(txt.contains("Анна Ким: Сегодня") && txt.contains("Говорящий 2: Дедлайн"), "{txt}");
        assert!(svc.set_speaker_names(&meta.id, vec![String::new(); 65]).is_err());
        assert!(svc.set_speaker_names("нет-такой", vec![]).is_err());
    }

    #[test]
    fn speakers_are_merged_and_reassigned_by_hand() {
        let dir = TempDir::new("edit-speakers");
        let svc = service(&dir, Some("ffmpeg".into()));
        let meta = svc.upload(&input_file(&dir, "a.wav")).unwrap();
        wait_status(&svc, &meta.id, Status::Done);
        // Второму дали имя, первому нет: после объединения имя остаётся.
        svc.set_speaker_names(&meta.id, vec!["".into(), "Анна".into()]).unwrap();
        let r = svc.edit_speakers(&meta.id, SpeakerEdit::Merge { from: 1, into: 0 }).unwrap();
        let speakers: Vec<_> = r.transcript.as_ref().unwrap().segments.iter().map(|s| s.speaker).collect();
        assert_eq!(speakers, vec![Some(0), Some(0)]);
        assert_eq!((r.meta.speakers, r.meta.speaker_names.clone()), (Some(1), vec!["Анна".to_string()]));
        assert_eq!(svc.get(&meta.id).unwrap().meta.speakers, Some(1), "правка сохранена");
        // Вторую реплику сказал новый человек.
        let r = svc.edit_speakers(&meta.id, SpeakerEdit::Assign { start_ms: 60_000, end_ms: 71_000, speaker: 1 }).unwrap();
        let speakers: Vec<_> = r.transcript.unwrap().segments.iter().map(|s| s.speaker).collect();
        assert_eq!(speakers, vec![Some(0), Some(1)]);
        assert_eq!(r.meta.speakers, Some(2));
        // Ошибки: несуществующий говорящий, пустое место, сам с собой.
        assert!(svc.edit_speakers(&meta.id, SpeakerEdit::Merge { from: 5, into: 0 }).is_err());
        assert!(svc.edit_speakers(&meta.id, SpeakerEdit::Merge { from: 0, into: 0 }).is_err());
        assert!(svc.edit_speakers(&meta.id, SpeakerEdit::Assign { start_ms: 0, end_ms: 1_000, speaker: 0 }).is_err());
        assert!(svc.edit_speakers(&meta.id, SpeakerEdit::Assign { start_ms: 0, end_ms: 5_000, speaker: 9 }).is_err());
        assert!(svc.rediarize(&meta.id, Some(0)).is_err());
        let edit: SpeakerEdit = serde_json::from_str(r#"{"kind":"merge","from":1,"into":0}"#).unwrap();
        assert_eq!(edit, SpeakerEdit::Merge { from: 1, into: 0 });
    }

    #[test]
    fn transcript_without_speakers_has_no_labels() {
        let t = Transcript { language: None, segments: vec![seg(3_000, 4_000, "привет", None)] };
        assert_eq!(export::to_txt("x", &t, &[]), "x\n\n[0:03] привет\n");
    }

    #[test]
    fn settings_are_validated_saved_and_applied() {
        let dir = TempDir::new("settings");
        let svc = service(&dir, Some("ffmpeg".into()));
        let bad = Settings { whisper_model: "нет".into(), ..Settings::default() };
        assert!(svc.set_settings(bad).is_err());
        assert_eq!(svc.get_settings(), Settings::default());
        let tiny = Settings { whisper_model: "tiny".into(), ..Settings::default() };
        svc.set_settings(tiny.clone()).unwrap();
        assert_eq!(Settings::load(&svc.storage().settings_path()), tiny);
        let meta = svc.upload(&input_file(&dir, "a.wav")).unwrap();
        assert_eq!(meta.model, "tiny", "новая запись берёт модель из настроек");
    }

    #[test]
    fn own_model_file_is_checked_on_change_but_a_vanished_one_does_not_block_other_settings() {
        let dir = TempDir::new("ownllm");
        let svc = service(&dir, Some("ffmpeg".into()));
        let model = dir.0.join("model.gguf");
        let with = |llm| Settings { llm, ..Settings::default() };
        // Нового выбора с несуществующим файлом нет.
        assert!(svc.set_settings(with(crate::llm::models::LlmChoice::File(model.clone()))).unwrap_err().to_string().contains("не найден"));
        std::fs::write(&model, b"GGUF").unwrap();
        let chosen = with(crate::llm::models::LlmChoice::File(model.clone()));
        svc.set_settings(chosen.clone()).unwrap();
        // Файл пропал: другие настройки по-прежнему сохраняются.
        std::fs::remove_file(&model).unwrap();
        let tiny = Settings { whisper_model: "tiny".into(), ..chosen };
        assert_eq!(svc.set_settings(tiny).unwrap().whisper_model, "tiny");
    }

    #[test]
    fn storage_items_are_listed_and_not_deleted_while_busy() {
        let dir = TempDir::new("storage");
        let svc = service(&dir, Some("ffmpeg".into()));
        let model = svc.storage().models_dir().join("ggml-medium.bin");
        std::fs::create_dir_all(model.parent().unwrap()).unwrap();
        std::fs::write(&model, vec![1u8; 4096]).unwrap();
        let usage = svc.storage_usage();
        assert!(usage.items.iter().any(|i| i.id == "whisper:medium" && i.bytes == 4096 && i.removable));
        assert!(usage.total_bytes >= 4096);
        // Пока запись обрабатывается, модели трогать нельзя.
        let busy = svc.upload(&input_file(&dir, "block.wav")).unwrap();
        wait_status(&svc, &busy.id, Status::Processing);
        assert!(svc.delete_storage_item("whisper:medium").unwrap_err().to_string().contains("обработка"));
        assert!(model.exists());
        let dest = dir.0.join("elsewhere");
        assert!(svc.relocate_data(&dest, &dir.0.join("default"), &mut |_, _| {}).unwrap_err().to_string().contains("обработка"));
        svc.cancel(&busy.id).unwrap();
        wait_status(&svc, &busy.id, Status::Interrupted);
        assert_eq!(svc.delete_storage_item("whisper:medium").unwrap(), 4096);
        assert!(!model.exists());
        assert!(svc.delete_storage_item("../settings").is_err());
        svc.shutdown();
    }

    #[test]
    fn ask_requires_done_record_and_question() {
        let dir = TempDir::new("ask");
        let svc = service(&dir, Some("ffmpeg".into()));
        assert!(svc.ask("нет-такой", "что").is_err());
        let busy = svc.upload(&input_file(&dir, "block.wav")).unwrap();
        wait_status(&svc, &busy.id, Status::Processing);
        assert!(svc.ask(&busy.id, "что").unwrap_err().to_string().contains("не расшифрована"));
        assert!(svc.ask(&busy.id, "  ").unwrap_err().to_string().contains("вопрос"));
        svc.shutdown();
    }

    #[test]
    fn ask_reports_stages_and_a_new_question_cancels_the_old_one() {
        use std::sync::atomic::AtomicBool;
        let dir = TempDir::new("stages");
        let st = Storage::open(&dir.0).unwrap();
        let events: Arc<Mutex<Vec<(String, AskStage)>>> = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let sink: Sink = Arc::new(move |e| {
            if let Event::Ask { id, stage, .. } = e {
                seen.lock().unwrap().push((id, stage));
            }
        });
        let svc = Service::with_processor(
            st.clone(),
            Arc::new(Mutex::new(Settings::default())),
            Fake { storage: st },
            Some("ffmpeg".into()),
            None,
            sink,
        )
        .unwrap();
        let meta = svc.upload(&input_file(&dir, "a.wav")).unwrap();
        wait_status(&svc, &meta.id, Status::Done);

        // Общий вопрос не ищет по словам (поиск стал бы загружать модель эмбеддингов).
        // Языковой модели нет: ответ собирается без неё, но этапы всё равно сообщаются.
        let r = svc.ask(&meta.id, "О чём запись?").unwrap();
        assert!(r.answer.llm_error.is_some());
        let got: Vec<AskStage> = events.lock().unwrap().iter().map(|(_, s)| *s).collect();
        assert_eq!(got, vec![AskStage::StartingModel, AskStage::Reading]);
        assert!(events.lock().unwrap().iter().all(|(id, _)| id == &meta.id));

        // Остановка без идущего ответа ничего не ломает, флаг убирается после ответа.
        svc.cancel_ask(&meta.id);
        svc.cancel_ask("нет-такой");
        assert!(svc.0.asks.lock().unwrap().is_empty());

        // Остановленный до начала ответ не возвращает результат.
        let flag = AtomicBool::new(true);
        let err = svc.ask_inner(&meta.id, "О чём запись?", &flag).unwrap_err();
        assert!(err.to_string().contains("остановлен"), "{err}");
    }

    #[test]
    fn shutdown_interrupts_current_record_and_keeps_queued_ones() {
        let dir = TempDir::new("shutdown");
        let svc = service(&dir, Some("ffmpeg".into()));
        let busy = svc.upload(&input_file(&dir, "block.wav")).unwrap();
        let waiting = svc.upload(&input_file(&dir, "b.wav")).unwrap();
        wait_status(&svc, &busy.id, Status::Processing);
        svc.shutdown();
        assert_eq!(svc.storage().read_meta(&busy.id).unwrap().status, Status::Interrupted);
        assert_eq!(svc.storage().read_meta(&waiting.id).unwrap().status, Status::Queued);
    }

    #[test]
    fn clip_without_ffmpeg_or_source_fails_clearly() {
        let dir = TempDir::new("clip");
        let no_ffmpeg = service(&dir, None);
        assert!(no_ffmpeg.clip("x", 0, 1000, "wav", None).unwrap_err().to_string().contains("ffmpeg"));
        let svc = service(&dir, Some("ffmpeg".into()));
        let meta = svc.storage().create("a", "tiny", None).unwrap();
        let err = svc.clip(&meta.id, 0, 1000, "wav", None).unwrap_err().to_string();
        assert!(err.contains("Исходный файл"), "{err}");
    }
}
