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

/// Занятое место по частям.
#[tauri::command]
pub fn storage_usage(service: State<'_, Service>) -> crate::data::Usage {
    service.storage_usage()
}

/// Удаляет модель или компонент. Возвращает освобождённое место в байтах.
#[tauri::command]
pub async fn delete_storage_item(service: State<'_, Service>, id: String) -> Result<u64, String> {
    blocking(&service, move |s| s.delete_storage_item(&id)).await
}

#[derive(serde::Serialize)]
pub struct DataLocation {
    pub path: String,
    pub default_path: String,
    /// Данные лежат не в папке по умолчанию.
    pub custom: bool,
    /// Папку задаёт переменная окружения `TRANSCRIBE_DATA_DIR`: из приложения её не сменить.
    pub env_override: bool,
}

fn env_override() -> bool {
    std::env::var_os(crate::storage::DATA_DIR_ENV).is_some_and(|v| !v.is_empty())
}

/// Где лежат данные сейчас и где по умолчанию.
#[tauri::command]
pub fn data_location(app: tauri::AppHandle, service: State<'_, Service>) -> Result<DataLocation, String> {
    use tauri::Manager;
    let default = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let path = service.storage().root().to_path_buf();
    Ok(DataLocation {
        custom: path != default,
        path: path.display().to_string(),
        default_path: default.display().to_string(),
        env_override: env_override(),
    })
}

/// Переносит данные в `dest` (без него — в папку по умолчанию). Ход виден по событию `storage_move`.
/// Возвращает файлы, которые не удалось убрать на старом месте. После успеха нужен перезапуск.
#[tauri::command]
pub async fn move_data(
    app: tauri::AppHandle,
    service: State<'_, Service>,
    dest: Option<String>,
) -> Result<Vec<String>, String> {
    use tauri::{Emitter, Manager};
    if env_override() {
        return Err("Папку данных задаёт переменная окружения TRANSCRIBE_DATA_DIR, из приложения её не сменить.".into());
    }
    let default = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    let dest = dest.map_or_else(|| default.clone(), PathBuf::from);
    blocking(&service, move |s| {
        let mut last = u64::MAX;
        let report = s.relocate_data(&dest, &default, &mut |done, total| {
            // Событие на каждый процент, а не на каждый блок копирования.
            let percent = if total > 0 { done * 100 / total } else { 100 };
            if percent != last {
                last = percent;
                let _ = app.emit("storage_move", serde_json::json!({ "done": done, "total": total }));
            }
        })?;
        Ok(report.leftovers)
    })
    .await
}

#[tauri::command]
pub fn cancel_move(service: State<'_, Service>) {
    service.cancel_move();
}

/// Перезапускает приложение (после переноса данных).
#[tauri::command]
pub fn restart_app(app: tauri::AppHandle, service: State<'_, Service>) {
    service.shutdown();
    app.restart();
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

/// Правит говорящих вручную: объединение или смена говорящего у отрезка.
#[tauri::command]
pub fn edit_speakers(
    service: State<'_, Service>,
    id: String,
    edit: crate::service::SpeakerEdit,
) -> Result<crate::service::Record, String> {
    service.edit_speakers(&id, edit).map_err(text)
}

/// Определяет говорящих заново без повторной расшифровки. Звук читается заново, это долго.
#[tauri::command]
pub async fn rediarize(
    service: State<'_, Service>,
    id: String,
    speakers: Option<u32>,
) -> Result<crate::service::Record, String> {
    blocking(&service, move |s| s.rediarize(&id, speakers)).await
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
        s.setup_install(
            &ids,
            std::sync::Arc::new(move |event| {
                let _ = app.emit("setup", event);
            }),
        )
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


#[tauri::command]
pub fn diagnostics_status() -> crate::diagnostics::Status {
    crate::diagnostics::status()
}

/// Отчёт собирается в отдельном потоке: `nvidia-smi` может отвечать несколько секунд.
#[tauri::command]
pub async fn diagnostics_report(service: State<'_, Service>) -> Result<String, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::diagnostics::report(service.storage(), &service.get_settings())
    })
    .await
    .map_err(|e| format!("внутренняя ошибка: {e}"))
}

#[tauri::command]
pub fn diagnostics_reenable_gpu(service: State<'_, Service>) -> Result<(), String> {
    crate::diagnostics::reenable_gpu(service.storage().root()).map_err(|e| e.to_string())
}

/// Показывает файл журнала в проводнике.
#[tauri::command]
pub fn open_log_folder(service: State<'_, Service>) -> Result<(), String> {
    let log = service.storage().log_path();
    if log.is_file() {
        tauri_plugin_opener::reveal_item_in_dir(log).map_err(|e| e.to_string())
    } else {
        tauri_plugin_opener::open_path(service.storage().root(), None::<&str>).map_err(|e| e.to_string())
    }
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
