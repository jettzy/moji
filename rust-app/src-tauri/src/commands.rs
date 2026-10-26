//! Команды Tauri. Только переходники к `Service`: ошибки уходят в интерфейс строкой,
//! долгие действия выполняются вне главного потока.

use std::path::PathBuf;

use tauri::State;

use crate::service::{AskResult, Record, Service, ServiceError};
use crate::settings::Settings;
use crate::storage::Meta;

fn text(e: ServiceError) -> String {
    e.to_string()
}

/// Выполняет блокирующее действие в отдельном потоке.
async fn blocking<T: Send + 'static>(
    service: &State<'_, Service>,
    work: impl FnOnce(Service) -> Result<T, ServiceError> + Send + 'static,
) -> Result<T, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || work(service))
        .await
        .map_err(|e| format!("внутренняя ошибка: {e}"))?
        .map_err(text)
}

#[tauri::command]
pub async fn upload(service: State<'_, Service>, path: String) -> Result<Meta, String> {
    blocking(&service, move |s| s.upload(&PathBuf::from(path))).await
}

#[tauri::command]
pub fn list(service: State<'_, Service>) -> Result<Vec<Meta>, String> {
    service.list().map_err(text)
}

#[tauri::command]
pub fn get(service: State<'_, Service>, id: String) -> Result<Record, String> {
    service.get(&id).map_err(text)
}

#[tauri::command]
pub async fn delete(service: State<'_, Service>, id: String) -> Result<(), String> {
    blocking(&service, move |s| s.delete(&id)).await
}

#[tauri::command]
pub fn retry(service: State<'_, Service>, id: String) -> Result<(), String> {
    service.retry(&id).map_err(text)
}

#[tauri::command]
pub fn cancel(service: State<'_, Service>, id: String) -> Result<(), String> {
    service.cancel(&id).map_err(text)
}

#[tauri::command]
pub async fn ask(
    service: State<'_, Service>,
    id: String,
    question: String,
) -> Result<AskResult, String> {
    blocking(&service, move |s| s.ask(&id, &question)).await
}

/// Вырезает отрезок. `dest` — путь для сохранения; без него файл остаётся в папке записи.
/// Возвращает путь к файлу.
#[tauri::command]
pub async fn clip(
    service: State<'_, Service>,
    id: String,
    start_ms: u64,
    end_ms: u64,
    format: String,
    dest: Option<String>,
) -> Result<String, String> {
    blocking(&service, move |s| {
        let dest = dest.map(PathBuf::from);
        s.clip(&id, start_ms, end_ms, &format, dest.as_deref())
    })
    .await
    .map(|p| p.display().to_string())
}

/// Останавливает ответ на вопрос по записи (если он идёт).
#[tauri::command]
pub fn cancel_ask(service: State<'_, Service>, id: String) {
    service.cancel_ask(&id);
}

#[tauri::command]
pub fn transcript_txt(service: State<'_, Service>, id: String) -> Result<String, String> {
    service.transcript_txt(&id).map_err(text)
}

/// История вопросов записи.
#[tauri::command]
pub fn get_chat(service: State<'_, Service>, id: String) -> Result<Vec<serde_json::Value>, String> {
    service.chat(&id).map_err(text)
}

/// Сохраняет историю вопросов записи.
#[tauri::command]
pub fn save_chat(
    service: State<'_, Service>,
    id: String,
    messages: Vec<serde_json::Value>,
) -> Result<(), String> {
    service.save_chat(&id, messages).map_err(text)
}

/// Переименовывает запись.
#[tauri::command]
pub fn rename_record(service: State<'_, Service>, id: String, name: String) -> Result<Meta, String> {
    service.rename(&id, &name).map_err(text)
}

/// Сохраняет имена говорящих записи.
#[tauri::command]
pub fn set_speaker_names(
    service: State<'_, Service>,
    id: String,
    names: Vec<String>,
) -> Result<Meta, String> {
    service.set_speaker_names(&id, names).map_err(text)
}

/// Сохраняет расшифровку в `dest` как `txt` или `srt`.
#[tauri::command]
pub async fn export_transcript(
    service: State<'_, Service>,
    id: String,
    format: String,
    dest: String,
) -> Result<(), String> {
    blocking(&service, move |s| s.export_transcript(&id, &format, &PathBuf::from(dest))).await
}

/// Путь к исходному файлу записи для плеера.
#[tauri::command]
pub fn audio_path(service: State<'_, Service>, id: String) -> Result<String, String> {
    service.audio_path(&id).map(|p| p.display().to_string()).map_err(text)
}

/// Открывает перечень сторонних лицензий, который лежит рядом с программой
/// (в разработке — в корне проекта).
#[tauri::command]
pub fn open_licenses() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let found = exe.ancestors().skip(1).take(6).find_map(|dir| {
        ["THIRD-PARTY-NOTICES.txt", "THIRD-PARTY-NOTICES.md"].iter().map(|n| dir.join(n)).find(|p| p.is_file())
    });
    let file = found.ok_or("Файл с лицензиями не найден рядом с программой.")?;
    tauri_plugin_opener::open_path(file, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn setup_status(service: State<'_, Service>) -> crate::service::SetupStatus {
    service.setup_status()
}

/// Скачивает компоненты; ход виден по событию `setup`. Команда возвращается, когда всё закончено.
#[tauri::command]
pub async fn setup_install(
    app: tauri::AppHandle,
    service: State<'_, Service>,
    ids: Vec<String>,
) -> Result<(), String> {
    use tauri::Emitter;
    blocking(&service, move |s| {
        s.setup_install(&ids, &mut |event| {
            let _ = app.emit("setup", event);
        })
    })
    .await
}

#[tauri::command]
pub fn setup_cancel(service: State<'_, Service>) {
    service.setup_cancel();
}

#[tauri::command]
pub fn get_settings(service: State<'_, Service>) -> Settings {
    service.get_settings()
}

#[tauri::command]
pub fn set_settings(
    service: State<'_, Service>,
    settings: Settings,
) -> Result<Settings, String> {
    service.set_settings(settings).map_err(text)
}


/// Отправляет событие очереди в интерфейс: `state` при смене статуса записи и `progress`
/// по ходу обработки. Ошибка отправки (окно закрыто) не важна.
pub fn emit_event(app: &tauri::AppHandle, event: crate::queue::Event) {
    use crate::queue::Event;
    use tauri::Emitter;
    let _ = match event {
        Event::State { id, status, error } => {
            app.emit("state", serde_json::json!({ "id": id, "status": status, "error": error }))
        }
        Event::Ask { id, stage, part } => {
            app.emit("ask_stage", serde_json::json!({ "id": id, "stage": stage, "part": part }))
        }
        Event::Progress { id, progress } => app.emit(
            "progress",
            serde_json::json!({
                "id": id,
                "stage": progress.stage,
                "percent": progress.percent,
                "device": progress.device,
            }),
        ),
    };
}
