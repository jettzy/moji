// Единственное место, где интерфейс говорит с Rust. В Tauri это invoke и события,
// в обычном браузере (npm run dev) — заглушка mock.js, чтобы можно было смотреть дизайн.

import { T } from "./strings.js";

const tauri = window.__TAURI__;
export const inTauri = Boolean(tauri?.core?.invoke);

let mockPromise;
const mock = () => (mockPromise ??= import("./mock.js"));

const call = async (cmd, args) =>
  inTauri ? tauri.core.invoke(cmd, args) : (await mock()).invoke(cmd, args);

export const api = {
  list: () => call("list"),
  get: (id) => call("get", { id }),
  upload: (path) => call("upload", { path }),
  remove: (id) => call("delete", { id }),
  cancel: (id) => call("cancel", { id }),
  retry: (id) => call("retry", { id }),
  ask: (id, question) => call("ask", { id, question }),
  clip: (id, startMs, endMs, format, dest = null) =>
    call("clip", { id, startMs, endMs, format, dest }),
  audioPath: (id) => call("audio_path", { id }),
  openLicenses: () => call("open_licenses"),
  setupStatus: () => call("setup_status"),
  setupInstall: (ids) => call("setup_install", { ids }),
  setupCancel: () => call("setup_cancel"),
  storageUsage: () => call("storage_usage"),
  deleteStorageItem: (id) => call("delete_storage_item", { id }),
  dataLocation: () => call("data_location"),
  moveData: (dest) => call("move_data", { dest }),
  cancelMove: () => call("cancel_move"),
  restartApp: () => call("restart_app"),
  cancelAsk: (id) => call("cancel_ask", { id }),
  getChat: (id) => call("get_chat", { id }),
  saveChat: (id, messages) => call("save_chat", { id, messages }),
  renameRecord: (id, name) => call("rename_record", { id, name }),
  setSpeakerNames: (id, names) => call("set_speaker_names", { id, names }),
  editSpeakers: (id, edit) => call("edit_speakers", { id, edit }),
  rediarize: (id, speakers) => call("rediarize", { id, speakers }),
  exportTranscript: (id, format, dest) => call("export_transcript", { id, format, dest }),
  transcriptTxt: (id) => call("transcript_txt", { id }),
  getSettings: () => call("get_settings"),
  setSettings: (settings) => call("set_settings", { settings }),
  diagnosticsStatus: () => call("diagnostics_status"),
  diagnosticsReport: () => call("diagnostics_report"),
  diagnosticsReenableGpu: () => call("diagnostics_reenable_gpu"),
  openLogFolder: () => call("open_log_folder"),
};

/** Подписка на события `state` и `progress`. Возвращает функцию отписки. */
export async function listen(name, handler) {
  if (inTauri) {
    return tauri.event.listen(name, (e) => handler(e.payload));
  }
  return (await mock()).listen(name, handler);
}

/** Пути перетащенных в окно файлов (только Tauri). В браузере — `File` через <input>. */
export async function listenDrop(handler) {
  if (!inTauri) return () => {};
  return tauri.event.listen("tauri://drag-drop", (e) => handler(e.payload.paths ?? []));
}

/**
 * Выбор файлов для загрузки. Возвращает массив путей (пустой, если пользователь отказался).
 * В браузере (заглушка) путём служит имя файла.
 */
export async function pickFiles() {
  if (inTauri) {
    const dialog = tauri.dialog;
    if (!dialog?.open) {
      throw T.files.pickUnavailable;
    }
    const picked = await dialog.open({
      multiple: true,
      filters: [{ name: T.files.mediaFilter, extensions: ["mp3", "wav", "m4a", "ogg", "flac", "aac", "mp4", "mkv", "webm"] }],
    });
    return picked == null ? [] : Array.isArray(picked) ? picked : [picked];
  }
  return new Promise((resolve) => {
    const input = Object.assign(document.createElement("input"), { type: "file", multiple: true, accept: "audio/*,video/*" });
    input.addEventListener("change", () => resolve([...input.files].map((f) => f.name)));
    input.addEventListener("cancel", () => resolve([]));
    input.click();
  });
}

/**
 * Выбор файла модели GGUF. Возвращает путь или `null`, если пользователь отказался.
 * В браузере (заглушка) путём служит имя файла.
 */
export async function pickGguf() {
  if (inTauri) {
    const dialog = tauri.dialog;
    if (!dialog?.open) throw T.files.pickUnavailable;
    const picked = await dialog.open({ multiple: false, filters: [{ name: T.settings.llm.fileDialogTitle, extensions: ["gguf"] }] });
    return picked ?? null;
  }
  return new Promise((resolve) => {
    const input = Object.assign(document.createElement("input"), { type: "file", accept: ".gguf" });
    input.addEventListener("change", () => resolve(input.files[0]?.name ?? null));
    input.addEventListener("cancel", () => resolve(null));
    input.click();
  });
}

/**
 * Выбор папки. Возвращает путь или `null`, если пользователь отказался.
 * В браузере (заглушка) возвращается условный путь.
 */
export async function pickFolder() {
  if (inTauri) {
    const dialog = tauri.dialog;
    if (!dialog?.open) throw T.files.pickUnavailable;
    return (await dialog.open({ directory: true, multiple: false })) ?? null;
  }
  return "D:\\Расшифровка";
}

/**
 * Диалог «Сохранить как». Возвращает путь или `null`, если пользователь отказался.
 * В браузере (заглушка) путём служит предложенное имя.
 */
export async function pickSavePath(defaultName, filters) {
  if (!inTauri) return defaultName;
  const dialog = tauri.dialog;
  if (!dialog?.save) throw T.files.saveUnavailable;
  return (await dialog.save({ defaultPath: defaultName, filters })) ?? null;
}

/**
 * Окно приложения для своей шапки (PLAN O4.7): системной рамки нет (`decorations: false`).
 * В браузере (заглушка) окна нет, кнопки ничего не делают.
 */
const appWindow = () => (inTauri ? tauri.window.getCurrentWindow() : null);
export const windowControls = {
  minimize: () => appWindow()?.minimize(),
  toggleMaximize: () => appWindow()?.toggleMaximize(),
  close: () => appWindow()?.close(),
  isMaximized: async () => (inTauri ? appWindow().isMaximized() : false),
  /** Вызывает `handler` при изменении размера окна. Возвращает отписку. */
  onResized: async (handler) => (inTauri ? appWindow().onResized(handler) : () => {}),
};

/**
 * Адрес звука записи для <audio>: в Tauri — asset://, в браузере (заглушка) звука нет.
 */
export async function audioUrl(id) {
  if (!inTauri) return null;
  return tauri.core.convertFileSrc(await api.audioPath(id));
}
