pub mod audio;
pub mod commands;
pub mod data;
pub mod diagnostics;
pub mod diarize;
pub mod export;
pub mod gpu_runtime;
pub mod llm;
pub mod logging;
pub mod provision;
pub mod queue;
mod resources;
pub mod search;
pub mod service;
pub mod settings;
pub mod storage;
pub mod transcribe;

// Learn more about Tauri commands at https://tauri.app/develop/calling-rust/
#[tauri::command]
fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        // Должен идти первым. Второй запуск передаёт управление первому и завершается.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            use tauri::Manager;
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            use tauri::Manager;
            let root = storage::data_root(app.path().app_local_data_dir()?);
            let st = storage::Storage::open(root)?;
            st.cleanup_tmp()?;
            // Журнал не обязателен: без него приложение работает.
            let debug = settings::Settings::load(&st.settings_path()).debug;
            if let Err(e) = logging::init(&st.log_path(), debug) {
                eprintln!("журнал не подключён: {e}");
            }
            diagnostics::install_crash_hooks(&st.log_path());
            match diagnostics::check_previous_run(st.root()) {
                diagnostics::PreviousRun::Clean => {}
                diagnostics::PreviousRun::Crashed { device, model, gpu_blocked } => tracing::error!(
                    device,
                    model,
                    gpu_blocked,
                    "прошлый запуск оборвался посреди расшифровки"
                ),
            }
            diagnostics::load_gpu_block(st.root());
            // Звук записей отдаётся интерфейсу через asset://, только из каталога данных.
            app.asset_protocol_scope().allow_directory(st.root(), true)?;
            // Скачанные ранее библиотеки CUDA подключаем до первой расшифровки.
            let gpu = gpu_runtime::preload(&st.cuda_dir());
            tracing::info!(root = %st.root().display(), gpu, "приложение запущено");
            let ffmpeg = audio::locate_ffmpeg()
                .map_err(|e| tracing::warn!("{e}"))
                .ok();
            let handle = app.handle().clone();
            let sink: queue::Sink = std::sync::Arc::new(move |e| commands::emit_event(&handle, e));
            let service = service::Service::new(
                st.clone(),
                ffmpeg,
                llm::models::default_ollama_dir(),
                sink,
            )?;
            app.manage(st);
            app.manage(service);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            greet,
            commands::upload,
            commands::list,
            commands::get,
            commands::delete,
            commands::cancel,
            commands::retry,
            commands::ask,
            commands::clip,
            commands::transcript_txt,
            commands::export_transcript,
            commands::storage_usage,
            commands::delete_storage_item,
            commands::data_location,
            commands::move_data,
            commands::cancel_move,
            commands::restart_app,
            commands::cancel_ask,
            commands::get_chat,
            commands::save_chat,
            commands::rename_record,
            commands::set_speaker_names,
            commands::edit_speakers,
            commands::rediarize,
            commands::audio_path,
            commands::open_licenses,
            commands::setup_status,
            commands::setup_install,
            commands::setup_cancel,
            commands::get_settings,
            commands::set_settings,
            commands::diagnostics_status,
            commands::diagnostics_report,
            commands::diagnostics_reenable_gpu,
            commands::open_log_folder,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Окно закрыто или приложение выходит иначе: остановить очередь и llama-server.
            if let tauri::RunEvent::Exit = event {
                use tauri::Manager;
                // Закрытие окна посреди расшифровки не авария.
                if let Some(st) = app.try_state::<storage::Storage>() {
                    diagnostics::clear_run_marker(st.root());
                }
                if let Some(service) = app.try_state::<service::Service>() {
                    service.shutdown();
                }
            }
        });
}
