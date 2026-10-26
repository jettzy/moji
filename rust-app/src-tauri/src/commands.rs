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

#[tauri::command]
pub fn transcript_txt(service: State<'_, Service>, id: String) -> Result<String, String> {
    service.transcript_txt(&id).map_err(text)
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
