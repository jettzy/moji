// Единственное место, где интерфейс говорит с Rust. В Tauri это invoke и события,
// в обычном браузере (npm run dev) — заглушка mock.js, чтобы можно было смотреть дизайн.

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
  transcriptTxt: (id) => call("transcript_txt", { id }),
  getSettings: () => call("get_settings"),
  setSettings: (settings) => call("set_settings", { settings }),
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
 * Выбор файла для загрузки. Возвращает путь или `null`, если пользователь отказался.
 * В браузере (заглушка) путём служит имя файла.
 */
export async function pickFile() {
  if (inTauri) {
    const dialog = tauri.dialog;
    if (!dialog?.open) {
      throw "Диалог выбора файла пока недоступен. Перетащите файл в окно.";
    }
    const picked = await dialog.open({
      multiple: false,
      filters: [{ name: "Аудио и видео", extensions: ["mp3", "wav", "m4a", "ogg", "flac", "aac", "mp4", "mkv", "webm"] }],
    });
    return picked ?? null;
  }
  return new Promise((resolve) => {
    const input = Object.assign(document.createElement("input"), { type: "file", accept: "audio/*,video/*" });
    input.addEventListener("change", () => resolve(input.files[0]?.name ?? null));
    input.addEventListener("cancel", () => resolve(null));
    input.click();
  });
}

/**
 * Адрес звука записи для <audio>: в Tauri — asset://, в браузере (заглушка) звука нет.
 */
export async function audioUrl(id) {
  if (!inTauri) return null;
  return tauri.core.convertFileSrc(await api.audioPath(id));
}
