//! Хранилище записей: папка на запись, `meta.json`, очистка временных файлов.
//!
//! Раскладка:
//! ```text
//! <root>/records/<id>/meta.json
//! <root>/records/<id>/source.<ext>   исходный файл
//! ```
//! Остальные файлы записи (расшифровка, индексы) добавляют следующие этапы.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::transcribe::whisper::Transcript;

type Migration = fn(&mut serde_json::Map<String, serde_json::Value>);

/// Миграции `meta.json`: элемент `i` переводит схему `i + 1` в `i + 2`.
/// Менять формат (удалять и переименовывать поля) только добавлением миграции в конец списка.
/// Миграция работает с «сырым» JSON, поэтому старые поля ещё доступны.
const MIGRATIONS: &[Migration] = &[
    // 1 -> 2: поле `speakers` (число говорящих после диаризации).
    |o| {
        o.entry("speakers").or_insert(serde_json::Value::Null);
    },
    // 2 -> 3: поле `speaker_names` (имена говорящих, заданные пользователем).
    |o| {
        o.entry("speaker_names").or_insert(serde_json::Value::Array(Vec::new()));
    },
];

/// Текущая версия формата `meta.json`: растёт сама при добавлении миграции.
pub const SCHEMA: u32 = 1 + MIGRATIONS.len() as u32;

/// Приводит `meta.json` к схеме `target`. Возвращает `true`, если что-то изменилось.
fn migrate_to(
    value: &mut serde_json::Value,
    migrations: &[Migration],
    target: u32,
) -> Result<bool, StorageError> {
    let obj = value
        .as_object_mut()
        .ok_or_else(|| StorageError::BadSchema("meta.json не объект".to_string()))?;
    let found = obj
        .get("schema")
        .and_then(|v| v.as_u64())
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v >= 1)
        .ok_or_else(|| StorageError::BadSchema("нет поля schema".to_string()))?;
    if found > target {
        return Err(StorageError::SchemaTooNew { found, supported: target });
    }
    for v in found..target {
        migrations[(v - 1) as usize](obj);
        obj.insert("schema".to_string(), (v + 1).into());
    }
    Ok(found != target)
}

const RECORDS_DIR: &str = "records";
const META_FILE: &str = "meta.json";
const TMP_EXT: &str = "tmp";
const TRANSCRIPT_FILE: &str = "transcript.json";
const CHAT_FILE: &str = "chat.json";

#[derive(Debug)]
pub enum StorageError {
    Io(io::Error),
    Json(serde_json::Error),
    /// Идентификатор содержит недопустимые символы.
    BadId(String),
    NotFound(String),
    /// Запись создана более новой версией приложения.
    SchemaTooNew { found: u32, supported: u32 },
    /// В `meta.json` нет корректной версии схемы.
    BadSchema(String),
}

impl fmt::Display for StorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "ошибка диска: {e}"),
            Self::Json(e) => write!(f, "повреждён meta.json: {e}"),
            Self::BadId(id) => write!(f, "недопустимый идентификатор записи: {id:?}"),
            Self::NotFound(id) => write!(f, "запись не найдена: {id}"),
            Self::SchemaTooNew { found, supported } => write!(
                f,
                "запись создана более новой версией приложения (схема {found}, поддерживается {supported})"
            ),
            Self::BadSchema(why) => write!(f, "некорректная схема meta.json: {why}"),
        }
    }
}

impl std::error::Error for StorageError {}

impl From<io::Error> for StorageError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<serde_json::Error> for StorageError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Processing,
    Done,
    Error,
    /// Обработку прервали (закрытие окна, отмена).
    Interrupted,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Meta {
    pub schema: u32,
    pub id: String,
    /// Исходное имя файла.
    pub name: String,
    pub status: Status,
    /// Секунды с начала эпохи Unix.
    pub created_at: u64,
    /// Модель whisper (small, medium, large-v3).
    pub model: String,
    /// Язык записи: код ("ru") или `None`, если определяется автоматически.
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    /// Текст ошибки для статуса `error`.
    #[serde(default)]
    pub error: Option<String>,
    /// Сколько говорящих нашла диаризация (схема 2). `None`: диаризация не выполнялась.
    #[serde(default)]
    pub speakers: Option<u32>,
    /// Имена говорящих (схема 3): `speaker_names[i]` — имя говорящего с номером `i`.
    /// Пустая строка или отсутствие элемента: «Говорящий N».
    #[serde(default)]
    pub speaker_names: Vec<String>,
}

/// Переменная окружения, переопределяющая каталог данных (для тестов и отладки).
pub const DATA_DIR_ENV: &str = "TRANSCRIBE_DATA_DIR";

/// Корень данных: непустое переопределение, иначе `default`
/// (в приложении это `app_local_data_dir()`, Local AppData, не Roaming).
pub fn resolve_root(override_dir: Option<std::ffi::OsString>, default: PathBuf) -> PathBuf {
    match override_dir {
        Some(p) if !p.is_empty() => PathBuf::from(p),
        _ => default,
    }
}

/// Корень данных с учётом `TRANSCRIBE_DATA_DIR`.
pub fn data_root(default: PathBuf) -> PathBuf {
    crate::data::resolve_data_root(std::env::var_os(DATA_DIR_ENV), default)
}

#[derive(Debug, Clone)]
pub struct Storage {
    root: PathBuf,
}

impl Storage {
    /// Открывает хранилище в `root`, создавая каталоги.
    pub fn open(root: impl Into<PathBuf>) -> Result<Self, StorageError> {
        let root = root.into();
        fs::create_dir_all(root.join(RECORDS_DIR))?;
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Каталог моделей.
    pub fn models_dir(&self) -> PathBuf {
        self.root.join("models")
    }

    /// Файл настроек.
    pub fn settings_path(&self) -> PathBuf {
        self.root.join(crate::settings::SETTINGS_FILE)
    }

    /// Каталог сборок llama.cpp.
    pub fn llama_dir(&self) -> PathBuf {
        self.root.join("llama")
    }

    /// Библиотеки CUDA (cuBLAS), скачанные приложением.
    pub fn cuda_dir(&self) -> PathBuf {
        self.root.join("cuda")
    }

    /// Файл журнала.
    pub fn log_path(&self) -> PathBuf {
        self.root.join("app.log")
    }

    fn records_dir(&self) -> PathBuf {
        self.root.join(RECORDS_DIR)
    }

    /// Папка записи. Идентификатор проверяется, чтобы нельзя было выйти из `records/`.
    pub fn record_dir(&self, id: &str) -> Result<PathBuf, StorageError> {
        let ok = !id.is_empty()
            && id.len() <= 64
            && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !ok {
            return Err(StorageError::BadId(id.to_string()));
        }
        Ok(self.records_dir().join(id))
    }

    /// Путь исходного файла записи. Расширение берётся из имени, без точки и в нижнем регистре.
    pub fn source_path(&self, id: &str, ext: &str) -> Result<PathBuf, StorageError> {
        let ext: String = ext
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .take(8)
            .collect::<String>()
            .to_ascii_lowercase();
        let file = if ext.is_empty() { "source".to_string() } else { format!("source.{ext}") };
        Ok(self.record_dir(id)?.join(file))
    }

    /// Создаёт запись в статусе `queued` и пишет `meta.json`.
    pub fn create(
        &self,
        name: &str,
        model: &str,
        language: Option<&str>,
    ) -> Result<Meta, StorageError> {
        let meta = Meta {
            schema: SCHEMA,
            id: new_id(),
            name: name.to_string(),
            status: Status::Queued,
            created_at: unix_secs(),
            model: model.to_string(),
            language: language.map(str::to_string),
            duration_sec: None,
            error: None,
            speakers: None,
            speaker_names: Vec::new(),
        };
        fs::create_dir_all(self.record_dir(&meta.id)?)?;
        self.write_meta(&meta)?;
        Ok(meta)
    }

    pub fn read_meta(&self, id: &str) -> Result<Meta, StorageError> {
        self.read_meta_with(id, MIGRATIONS, SCHEMA)
    }

    /// Чтение с заданным списком миграций (в тестах подставляются свои).
    fn read_meta_with(
        &self,
        id: &str,
        migrations: &[Migration],
        target: u32,
    ) -> Result<Meta, StorageError> {
        let path = self.record_dir(id)?.join(META_FILE);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(StorageError::NotFound(id.to_string()));
            }
            Err(e) => return Err(e.into()),
        };
        let mut value: serde_json::Value = serde_json::from_slice(&bytes)?;
        let migrated = migrate_to(&mut value, migrations, target)?;
        let meta: Meta = serde_json::from_value(value)?;
        if migrated {
            // Старый файл заменяется атомарно; сбой записи не мешает прочитать запись.
            let _ = self.write_meta(&meta);
        }
        Ok(meta)
    }

    /// Расшифровка записи (`transcript.json`). Поля сегментов добавляются с `#[serde(default)]`,
    /// поэтому старые файлы читаются без миграции.
    pub fn read_transcript(&self, id: &str) -> Result<Transcript, StorageError> {
        match fs::read(self.record_dir(id)?.join(TRANSCRIPT_FILE)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Err(StorageError::NotFound(id.to_string()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// История вопросов и ответов записи. Формат сообщений задаёт интерфейс, здесь это
    /// просто список JSON-объектов. Нет файла или он повреждён: история пуста.
    pub fn read_chat(&self, id: &str) -> Result<Vec<serde_json::Value>, StorageError> {
        match fs::read(self.record_dir(id)?.join(CHAT_FILE)) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e.into()),
        }
    }

    /// Атомарная запись истории вопросов. Пустой список удаляет файл.
    pub fn write_chat(&self, id: &str, messages: &[serde_json::Value]) -> Result<(), StorageError> {
        let dir = self.record_dir(id)?;
        let path = dir.join(CHAT_FILE);
        if messages.is_empty() {
            return match fs::remove_file(&path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e.into()),
            };
        }
        let tmp = dir.join(format!("{CHAT_FILE}.{TMP_EXT}"));
        fs::write(&tmp, serde_json::to_vec_pretty(messages)?)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    /// Атомарная запись расшифровки, как у `meta.json`.
    pub fn write_transcript(&self, id: &str, transcript: &Transcript) -> Result<(), StorageError> {
        let dir = self.record_dir(id)?;
        let tmp = dir.join(format!("{TRANSCRIPT_FILE}.{TMP_EXT}"));
        fs::write(&tmp, serde_json::to_vec_pretty(transcript)?)?;
        fs::rename(&tmp, dir.join(TRANSCRIPT_FILE))?;
        Ok(())
    }

    /// Атомарная запись: сначала во временный файл, потом переименование.
    /// При сбое посреди записи старый `meta.json` остаётся целым.
    pub fn write_meta(&self, meta: &Meta) -> Result<(), StorageError> {
        let dir = self.record_dir(&meta.id)?;
        let tmp = dir.join(format!("{META_FILE}.{TMP_EXT}"));
        fs::write(&tmp, serde_json::to_vec_pretty(meta)?)?;
        fs::rename(&tmp, dir.join(META_FILE))?;
        Ok(())
    }

    /// Все записи, новые первыми. Папки с нечитаемым `meta.json` пропускаются.
    pub fn list(&self) -> Result<Vec<Meta>, StorageError> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.records_dir())? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let Some(id) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if let Ok(meta) = self.read_meta(&id) {
                out.push(meta);
            }
        }
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        Ok(out)
    }

    pub fn delete(&self, id: &str) -> Result<(), StorageError> {
        let dir = self.record_dir(id)?;
        match fs::remove_dir_all(&dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                Err(StorageError::NotFound(id.to_string()))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Удаляет временные файлы `*.tmp` в корне и в папках записей.
    /// Возвращает число удалённых файлов. Вызывать при старте.
    pub fn cleanup_tmp(&self) -> Result<usize, StorageError> {
        let mut removed = remove_tmp_in(&self.root)?;
        // Недокачанные модели лежат в `models/*.tmp`: из них скачивание продолжается,
        // поэтому удаляем только давно брошенные.
        if self.models_dir().is_dir() {
            removed += remove_stale_tmp_in(&self.models_dir(), STALE_DOWNLOAD)?;
        }
        for entry in fs::read_dir(self.records_dir())? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                removed += remove_tmp_in(&entry.path())?;
            }
        }
        Ok(removed)
    }
}

/// Недокачанный файл старше этого срока считается брошенным.
const STALE_DOWNLOAD: std::time::Duration = std::time::Duration::from_secs(14 * 24 * 3600);

fn remove_stale_tmp_in(dir: &Path, max_age: std::time::Duration) -> Result<usize, StorageError> {
    let mut removed = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let is_tmp = path.extension().and_then(|e| e.to_str()) == Some(TMP_EXT);
        if !is_tmp || !entry.file_type()?.is_file() {
            continue;
        }
        let age = entry.metadata()?.modified().ok().and_then(|m| m.elapsed().ok()).unwrap_or_default();
        if age >= max_age {
            fs::remove_file(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn remove_tmp_in(dir: &Path) -> Result<usize, StorageError> {
    let mut removed = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let is_tmp = path.extension().and_then(|e| e.to_str()) == Some(TMP_EXT);
        if is_tmp && entry.file_type()?.is_file() {
            fs::remove_file(&path)?;
            removed += 1;
        }
    }
    Ok(removed)
}

fn unix_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Время в миллисекундах плюс счётчик: уникально в пределах процесса и сортируется по времени.
fn new_id() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    format!("{ms:012x}{:04x}", COUNTER.fetch_add(1, Ordering::Relaxed) & 0xffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Временный каталог, удаляется при выходе из теста.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("rust-app-test-{tag}-{}", new_id()));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn storage(tag: &str) -> (TempDir, Storage) {
        let dir = TempDir::new(tag);
        let st = Storage::open(dir.0.join("data")).unwrap();
        (dir, st)
    }

    #[test]
    fn create_and_read_back() {
        let (_d, st) = storage("create");
        let meta = st.create("встреча.mp3", "small", Some("ru")).unwrap();
        assert_eq!(meta.schema, SCHEMA);
        assert_eq!(meta.status, Status::Queued);
        assert_eq!(st.read_meta(&meta.id).unwrap(), meta);
    }

    #[test]
    fn write_meta_replaces_existing() {
        let (_d, st) = storage("replace");
        let mut meta = st.create("a.wav", "small", None).unwrap();
        meta.status = Status::Done;
        meta.duration_sec = Some(12.5);
        st.write_meta(&meta).unwrap();
        assert_eq!(st.read_meta(&meta.id).unwrap().status, Status::Done);
        assert_eq!(st.read_meta(&meta.id).unwrap().duration_sec, Some(12.5));
    }

    #[test]
    fn missing_optional_fields_use_defaults() {
        let (_d, st) = storage("defaults");
        let id = "abc123";
        fs::create_dir_all(st.record_dir(id).unwrap()).unwrap();
        fs::write(
            st.record_dir(id).unwrap().join(META_FILE),
            r#"{"schema":1,"id":"abc123","name":"x.mp3","status":"done","created_at":1,"model":"small"}"#,
        )
        .unwrap();
        let meta = st.read_meta(id).unwrap();
        assert_eq!(meta.language, None);
        assert_eq!(meta.error, None);
    }

    #[test]
    fn list_orders_newest_first_and_skips_broken() {
        let (_d, st) = storage("list");
        let a = st.create("a.mp3", "small", None).unwrap();
        let b = st.create("b.mp3", "small", None).unwrap();
        let mut a2 = a.clone();
        a2.created_at = 100;
        st.write_meta(&a2).unwrap();
        let mut b2 = b.clone();
        b2.created_at = 200;
        st.write_meta(&b2).unwrap();
        let broken = st.record_dir("broken").unwrap();
        fs::create_dir_all(&broken).unwrap();
        fs::write(broken.join(META_FILE), "{не json").unwrap();

        let ids: Vec<_> = st.list().unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(ids, vec![b.id, a.id]);
    }

    #[test]
    fn delete_removes_folder_and_reports_missing() {
        let (_d, st) = storage("delete");
        let meta = st.create("a.mp3", "small", None).unwrap();
        st.delete(&meta.id).unwrap();
        assert!(!st.record_dir(&meta.id).unwrap().exists());
        assert!(matches!(st.delete(&meta.id), Err(StorageError::NotFound(_))));
        assert!(matches!(st.read_meta(&meta.id), Err(StorageError::NotFound(_))));
    }

    #[test]
    fn cleanup_removes_only_tmp_files() {
        let (_d, st) = storage("cleanup");
        let meta = st.create("a.mp3", "small", None).unwrap();
        let dir = st.record_dir(&meta.id).unwrap();
        fs::write(dir.join("meta.json.tmp"), "x").unwrap();
        fs::write(dir.join("part.tmp"), "x").unwrap();
        fs::write(dir.join("source.mp3"), "audio").unwrap();
        fs::write(st.root().join("download.tmp"), "x").unwrap();
        fs::create_dir_all(st.models_dir()).unwrap();
        fs::write(st.models_dir().join("ggml-small.bin.tmp"), "x").unwrap();
        fs::write(st.models_dir().join("ggml-small.bin"), "x").unwrap();
        // Свежий остаток скачивания остаётся для докачки, давний (старше 14 дней) удаляется.
        let old = fs::File::create(st.models_dir().join("old.bin.tmp")).unwrap();
        old.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(15 * 24 * 3600)).unwrap();
        drop(old);

        assert_eq!(st.cleanup_tmp().unwrap(), 4);
        assert!(st.models_dir().join("ggml-small.bin.tmp").exists());
        assert!(!st.models_dir().join("old.bin.tmp").exists());
        assert!(st.models_dir().join("ggml-small.bin").exists());
        assert!(dir.join("source.mp3").exists());
        assert!(dir.join("meta.json").exists());
        assert!(!dir.join("part.tmp").exists());
        assert_eq!(st.cleanup_tmp().unwrap(), 0);
    }

    #[test]
    fn ids_cannot_escape_records_dir() {
        let (_d, st) = storage("ids");
        for bad in ["", "..", "../x", "a/b", "a\\b", "a.b", "имя"] {
            assert!(matches!(st.record_dir(bad), Err(StorageError::BadId(_))), "{bad:?}");
        }
        assert!(st.record_dir("0123abcd-EF_9").is_ok());
    }

    #[test]
    fn source_path_sanitizes_extension() {
        let (_d, st) = storage("source");
        let p = st.source_path("abc", "MP3").unwrap();
        assert_eq!(p.file_name().unwrap(), "source.mp3");
        let p = st.source_path("abc", "../../x").unwrap();
        assert_eq!(p.file_name().unwrap(), "source.x");
        let p = st.source_path("abc", "").unwrap();
        assert_eq!(p.file_name().unwrap(), "source");
    }

    fn rename_title_to_name(o: &mut serde_json::Map<String, serde_json::Value>) {
        if let Some(v) = o.remove("title") {
            o.insert("name".to_string(), v);
        }
    }

    fn add_model(o: &mut serde_json::Map<String, serde_json::Value>) {
        o.entry("model").or_insert("small".into());
    }

    #[test]
    fn migrations_run_in_order_and_bump_schema() {
        let mut v = serde_json::json!({"schema": 1, "title": "x.mp3"});
        let list: &[Migration] = &[rename_title_to_name, add_model];
        assert!(migrate_to(&mut v, list, 3).unwrap());
        assert_eq!(v["schema"], 3);
        assert_eq!(v["name"], "x.mp3");
        assert_eq!(v["model"], "small");
        assert!(v.get("title").is_none());
        // Повторный запуск ничего не меняет.
        assert!(!migrate_to(&mut v, list, 3).unwrap());
    }

    #[test]
    fn migration_starts_from_found_schema() {
        let mut v = serde_json::json!({"schema": 2, "title": "keep"});
        let list: &[Migration] = &[rename_title_to_name, add_model];
        migrate_to(&mut v, list, 3).unwrap();
        assert_eq!(v["title"], "keep");
        assert_eq!(v["model"], "small");
    }

    #[test]
    fn newer_or_missing_schema_is_rejected() {
        let mut v = serde_json::json!({"schema": 5});
        assert!(matches!(
            migrate_to(&mut v, &[], 1),
            Err(StorageError::SchemaTooNew { found: 5, supported: 1 })
        ));
        for bad in [serde_json::json!({}), serde_json::json!({"schema": 0}), serde_json::json!([])] {
            let mut bad = bad;
            assert!(matches!(migrate_to(&mut bad, &[], 1), Err(StorageError::BadSchema(_))));
        }
    }

    #[test]
    fn read_meta_rejects_newer_schema() {
        let (_d, st) = storage("newer");
        let meta = st.create("a.mp3", "small", None).unwrap();
        let path = st.record_dir(&meta.id).unwrap().join(META_FILE);
        let text = fs::read_to_string(&path).unwrap().replace(&format!("\"schema\": {SCHEMA}"), "\"schema\": 99");
        fs::write(&path, text).unwrap();
        assert!(matches!(st.read_meta(&meta.id), Err(StorageError::SchemaTooNew { .. })));
    }

    #[test]
    fn read_meta_migrates_old_file_and_rewrites_it() {
        let (_d, st) = storage("migrate-disk");
        let id = "old1";
        let dir = st.record_dir(id).unwrap();
        fs::create_dir_all(&dir).unwrap();
        // Схема 1 с «старым» полем title вместо name.
        fs::write(
            dir.join(META_FILE),
            r#"{"schema":1,"id":"old1","title":"x.mp3","status":"done","created_at":1,"model":"small"}"#,
        )
        .unwrap();

        let list: &[Migration] = &[rename_title_to_name];
        let meta = st.read_meta_with(id, list, 2).unwrap();
        assert_eq!(meta.name, "x.mp3");
        assert_eq!(meta.schema, 2);

        // Файл на диске уже в новой схеме и читается без миграций.
        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(META_FILE)).unwrap()).unwrap();
        assert_eq!(raw["schema"], 2);
        assert!(raw.get("title").is_none());
        assert_eq!(st.read_meta_with(id, &[], 2).unwrap(), meta);
    }

    #[test]
    fn meta_roundtrip_keeps_all_fields_and_snake_case_status() {
        let (_d, st) = storage("roundtrip");
        let mut meta = st.create("a.mp3", "large-v3", Some("ru")).unwrap();
        meta.status = Status::Interrupted;
        meta.duration_sec = Some(61.25);
        meta.error = Some("сбой".to_string());
        st.write_meta(&meta).unwrap();
        assert_eq!(st.read_meta(&meta.id).unwrap(), meta);
        let text = fs::read_to_string(st.record_dir(&meta.id).unwrap().join(META_FILE)).unwrap();
        assert!(text.contains("\"interrupted\""));
    }

    #[test]
    fn schema_one_meta_is_migrated_to_current_with_speakers_field() {
        assert_eq!(SCHEMA, 3);
        let (_d, st) = storage("v1");
        let id = "v1rec";
        let dir = st.record_dir(id).unwrap();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(META_FILE),
            r#"{"schema":1,"id":"v1rec","name":"a.mp3","status":"done","created_at":5,"model":"small","language":"ru"}"#,
        )
        .unwrap();
        let meta = st.read_meta(id).unwrap();
        assert_eq!((meta.schema, meta.speakers, meta.language.as_deref()), (3, None, Some("ru")));
        assert!(meta.speaker_names.is_empty());
        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join(META_FILE)).unwrap()).unwrap();
        assert_eq!(raw["schema"], 3);
        assert!(raw["speakers"].is_null());
    }

    #[test]
    fn chat_roundtrip_empty_and_corrupt() {
        let (_d, st) = storage("chat");
        let meta = st.create("a.mp3", "small", None).unwrap();
        assert!(st.read_chat(&meta.id).unwrap().is_empty());
        let msgs = vec![serde_json::json!({"role": "user", "text": "Что решили?"}), serde_json::json!({"role": "bot", "text": "Срок."})];
        st.write_chat(&meta.id, &msgs).unwrap();
        assert_eq!(st.read_chat(&meta.id).unwrap(), msgs);
        let path = st.record_dir(&meta.id).unwrap().join(CHAT_FILE);
        fs::write(&path, "{ не json").unwrap();
        assert!(st.read_chat(&meta.id).unwrap().is_empty(), "повреждённый файл не мешает работе");
        st.write_chat(&meta.id, &msgs).unwrap();
        st.write_chat(&meta.id, &[]).unwrap();
        assert!(!path.exists());
        st.write_chat(&meta.id, &[]).unwrap();
        assert!(st.read_chat("нет-такой").is_err() || st.read_chat("нет-такой").unwrap().is_empty());
    }

    #[test]
    fn transcript_roundtrip_with_and_without_speakers() {
        use crate::transcribe::whisper::Segment;
        let (_d, st) = storage("transcript");
        let meta = st.create("a.mp3", "small", None).unwrap();
        assert!(matches!(st.read_transcript(&meta.id), Err(StorageError::NotFound(_))));
        let t = Transcript {
            language: Some("ru".into()),
            segments: vec![
                Segment { start_ms: 0, end_ms: 1000, text: "привет".into(), speaker: Some(1) },
                Segment { start_ms: 1000, end_ms: 2000, text: "пока".into(), speaker: None },
            ],
        };
        st.write_transcript(&meta.id, &t).unwrap();
        assert_eq!(st.read_transcript(&meta.id).unwrap(), t);
        // Файл без поля speaker (до этапа E) читается.
        let path = st.record_dir(&meta.id).unwrap().join(TRANSCRIPT_FILE);
        fs::write(&path, r#"{"language":"ru","segments":[{"start_ms":0,"end_ms":5,"text":"x"}]}"#)
            .unwrap();
        assert_eq!(st.read_transcript(&meta.id).unwrap().segments[0].speaker, None);
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn resolve_root_prefers_nonempty_override() {
        let def = PathBuf::from("default");
        assert_eq!(resolve_root(Some("custom".into()), def.clone()), PathBuf::from("custom"));
        assert_eq!(resolve_root(Some("".into()), def.clone()), def);
        assert_eq!(resolve_root(None, def.clone()), def);
    }

    #[test]
    fn models_and_log_live_in_root() {
        let (_d, st) = storage("paths");
        assert_eq!(st.models_dir(), st.root().join("models"));
        assert_eq!(st.log_path(), st.root().join("app.log"));
    }

    #[test]
    fn new_ids_are_unique() {
        let ids: std::collections::HashSet<_> = (0..1000).map(|_| new_id()).collect();
        assert_eq!(ids.len(), 1000);
    }
}
