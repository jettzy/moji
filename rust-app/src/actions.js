// Действия пользователя: меняют состояние и вызывают бэкенд. Экраны только рисуют.

import { api, pickFiles, pickSavePath } from "./api.js";
import { get, set } from "./state.js";
import { T } from "./strings.js";
import { confirmDialog, formatTime } from "./ui.js";

let noticeTimer = 0;
/** Номер вопроса: ответ на остановленный вопрос отбрасывается. */
let askTurn = 0;

export function notify(message) {
  clearTimeout(noticeTimer);
  set({ notice: String(message) });
  noticeTimer = setTimeout(() => set({ notice: null }), 6000);
}

async function guard(work) {
  try {
    return await work();
  } catch (e) {
    notify(e?.message ?? e);
    return undefined;
  }
}

/** Имя файла без расширения и без символов, недопустимых в Windows. */
const safeBase = (name) => String(name ?? T.files.defaultName).replace(/\.[^.\s]{1,5}$/u, "").replace(/[\\/:*?"<>|]/gu, "_");

async function refreshList() {
  const records = await api.list();
  set({ records });
}

async function loadCurrent(id) {
  const current = await api.get(id);
  if (get().selectedId === id) set({ current });
}

export const actions = {
  home() {
    set({ view: "home", selectedId: null, current: null });
  },

  settings() {
    set({ view: "settings", selectedId: null, current: null });
  },

  open(id) {
    set({ view: "record", selectedId: id, current: null });
    return guard(() => loadCurrent(id));
  },

  async pickAndUpload() {
    await guard(async () => {
      const paths = await pickFiles();
      if (paths.length) await actions.uploadMany(paths);
    });
  },

  /** Добавляет несколько файлов по очереди. Ошибка одного не мешает остальным: в конце сообщаем, какие не добавились. */
  async uploadMany(paths) {
    const failed = [];
    let added = 0;
    for (const path of paths) {
      try {
        await api.upload(path);
        added += 1;
      } catch (e) {
        failed.push(`${String(path).split(/[\\/]/).pop()} (${e?.message ?? e})`);
      }
    }
    await guard(async () => {
      await refreshList();
      set({ view: "home", selectedId: null, current: null });
    });
    if (failed.length) notify(T.files.uploadFailed(failed.join(", ")));
    else if (added > 1) notify(T.files.uploadedMany(added));
  },

  /** Загружает сохранённую историю вопросов записи в `chats` (один раз за сеанс). */
  loadChat(id) {
    if (id in get().chats) return Promise.resolve();
    return guard(async () => {
      const messages = await api.getChat(id);
      // За время загрузки пользователь мог уже задать вопрос: тогда его сообщения важнее.
      if (!(id in get().chats)) set({ chats: { ...get().chats, [id]: messages } });
    });
  },

  /**
   * Задаёт вопрос по записи. Пока ответ готовится, вопрос лежит в `asking[id]`; ответ дописывается
   * в историю, даже если панель вопросов за это время закрыли или открыли другую запись.
   */
  async ask(id, question) {
    if (get().asking[id]) return;
    // Сначала история с диска: иначе сохранение после ответа затёрло бы её одним новым вопросом.
    await actions.loadChat(id);
    if (get().asking[id]) return;
    const turn = ++askTurn;
    set({
      chats: { ...get().chats, [id]: [...(get().chats[id] ?? []), { role: "user", text: question }] },
      asking: { ...get().asking, [id]: { turn, question, stage: null, part: null, firstPartAt: 0, at: 0, long: false } },
    });
    let reply;
    try {
      const r = await api.ask(id, question);
      reply = { role: "bot", text: r.text, hits: r.hits, note: r.llm_error, general: r.general };
    } catch (e) {
      reply = { role: "bot", text: String(e?.message ?? e), hits: [], error: true };
    }
    // Вопрос остановили: ответ на него не нужен.
    if (get().asking[id]?.turn !== turn) return;
    const { [id]: _, ...asking } = get().asking;
    set({ chats: { ...get().chats, [id]: [...(get().chats[id] ?? []), reply] }, asking });
    actions.saveChat(id);
  },

  /** Останавливает ответ: вопрос убирается из истории. Возвращает текст вопроса или `null`. */
  stopAsk(id) {
    const pending = get().asking[id];
    if (!pending) return null;
    api.cancelAsk(id).catch(() => {});
    const { [id]: _, ...asking } = get().asking;
    set({ chats: { ...get().chats, [id]: (get().chats[id] ?? []).slice(0, -1) }, asking });
    notify(T.ask.stopped);
    return pending.question;
  },

  /** Сохраняет историю вопросов записи. Ответы-ошибки не сохраняются. */
  saveChat(id) {
    const messages = (get().chats[id] ?? []).filter((m) => !m.error);
    return guard(() => api.saveChat(id, messages));
  },

  /** Очищает историю вопросов после подтверждения. Возвращает `true`, если очистили. */
  async clearChat(id) {
    const ok = await confirmDialog({
      title: T.ask.clearTitle,
      text: T.ask.clearText,
      confirm: T.ask.clearConfirm,
      cancel: T.confirmDelete.cancel,
      danger: true,
    });
    if (!ok) return false;
    set({ chats: { ...get().chats, [id]: [] } });
    await actions.saveChat(id);
    return true;
  },

  /** Переименовывает запись. Открытая запись и список обновляются на месте. Возвращает новое имя или `undefined`. */
  renameRecord(id, name) {
    return guard(async () => {
      const meta = await api.renameRecord(id, name);
      const current = get().current;
      if (current?.meta.id === id) current.meta.name = meta.name;
      set({ records: get().records.map((r) => (r.id === id ? { ...r, name: meta.name } : r)) });
      return meta.name;
    });
  },

  upload(path) {
    return guard(async () => {
      const meta = await api.upload(path);
      await refreshList();
      set({ view: "home", selectedId: null, current: null });
      return meta;
    });
  },

  remove(id) {
    return guard(async () => {
      const name = get().records.find((r) => r.id === id)?.name ?? get().current?.meta.name ?? "";
      const ok = await confirmDialog({
        title: T.confirmDelete.title,
        text: T.confirmDelete.text(name),
        confirm: T.confirmDelete.confirm,
        cancel: T.confirmDelete.cancel,
        danger: true,
      });
      if (!ok) return;
      await api.remove(id);
      await refreshList();
      if (get().selectedId === id) actions.home();
    });
  },

  cancel(id) {
    return guard(() => api.cancel(id));
  },

  /** Обработать запись заново (после ошибки, прерывания или чтобы определить говорящих). */
  retry(id) {
    return guard(async () => {
      await api.retry(id);
      await refreshList();
      await loadCurrent(id);
    });
  },

  copyText(id) {
    return guard(async () => {
      const text = await api.transcriptTxt(id);
      await navigator.clipboard.writeText(text);
      notify(T.record.copied);
    });
  },

  /**
   * Сохраняет имена говорящих. Открытая запись обновляется на месте, без `set`:
   * иначе экран записи перерисуется и плеер собьётся.
   */
  renameSpeakers(id, names) {
    return guard(async () => {
      const meta = await api.setSpeakerNames(id, names);
      const current = get().current;
      if (current?.meta.id === id) current.meta.speaker_names = meta.speaker_names;
      return meta.speaker_names;
    });
  },

  /**
   * Правит говорящих: `{ kind: "merge", from, into }` или `{ kind: "assign", start_ms, end_ms, speaker }`.
   * Экран записи перерисовывается с новой разметкой.
   */
  editSpeakers(id, edit) {
    return guard(async () => {
      const record = await api.editSpeakers(id, edit);
      if (get().selectedId === id) set({ current: record });
      await refreshList();
    });
  },

  /** Определяет говорящих заново (`speakers` — точное число или `null`). Долго: звук читается заново. */
  rediarize(id, speakers) {
    return guard(async () => {
      const record = await api.rediarize(id, speakers);
      if (get().selectedId === id) set({ current: record });
      await refreshList();
      notify(T.record.redetected(record.meta.speakers ?? 0));
    });
  },

  /** Сохраняет расшифровку в файл `.txt` или `.srt` через диалог «Сохранить как». */
  exportAs(id, format, name) {
    return guard(async () => {
      const label = format === "srt" ? T.files.saveSrt : T.files.saveTxt;
      const dest = await pickSavePath(`${safeBase(name)}.${format}`, [{ name: label, extensions: [format] }]);
      if (!dest) return;
      await api.exportTranscript(id, format, dest);
      notify(T.record.savedTo(dest));
    });
  },

  /**
   * Вырезает отрезок записи и сохраняет через диалог «Сохранить как». Формат (mp3 или wav) берётся
   * из расширения выбранного файла; без расширения сохраняется mp3.
   */
  clip(id, startMs, endMs) {
    return guard(async () => {
      const name = get().current?.meta.id === id ? get().current.meta.name : get().records.find((r) => r.id === id)?.name;
      const span = `${formatTime(startMs)}–${formatTime(endMs)}`.replaceAll(":", "-");
      const picked = await pickSavePath(`${safeBase(name)} ${span}.mp3`, [
        { name: T.files.clipMp3, extensions: ["mp3"] },
        { name: T.files.clipWav, extensions: ["wav"] },
      ]);
      if (!picked) return;
      const format = /\.wav$/iu.test(picked) ? "wav" : "mp3";
      const dest = /\.(mp3|wav)$/iu.test(picked) ? picked : `${picked}.${format}`;
      const path = await api.clip(id, startMs, endMs, format, dest);
      notify(T.record.clipSaved(path));
    });
  },

  setupOpen() {
    set({ view: "setup", selectedId: null, current: null });
  },

  setupRefresh() {
    return guard(async () => {
      const [setup, settings] = await Promise.all([api.setupStatus(), get().settings ?? api.getSettings()]);
      set({ setup, settings });
    });
  },

  /** При запуске: если нет модели распознавания, сразу открываем экран подготовки. */
  async setupBoot() {
    await actions.setupRefresh();
    const status = get().setup;
    // Нет выбранной модели, но на компьютере есть другая (например, из Ollama): берём её, качать нечего.
    const llm = status?.components.find((c) => c.id === "llm");
    const ready = status?.llm_options.find((o) => o.available);
    if (llm && !llm.installed && ready) await actions.chooseLlm(ready.choice);
    if (get().setup?.components.some((c) => c.required && !c.installed)) actions.setupOpen();
  },

  setupInstall(ids) {
    return guard(async () => {
      set({ setupProgress: {}, setup: { ...get().setup, installing: true } });
      try {
        await api.setupInstall(ids);
      } finally {
        await actions.setupRefresh();
      }
    });
  },

  setupCancel() {
    return guard(() => api.setupCancel());
  },

  /** Делает модель Whisper основной для новых записей и обновляет состав компонентов. */
  async chooseWhisper(name) {
    await guard(async () => {
      const settings = get().settings ?? (await api.getSettings());
      set({ settings: await api.setSettings({ ...settings, whisper_model: name }) });
      await actions.setupRefresh();
    });
  },

  async chooseLlm(choice) {
    await guard(async () => {
      const settings = get().settings ?? (await api.getSettings());
      set({ settings: await api.setSettings({ ...settings, llm: choice }) });
      await actions.setupRefresh();
    });
  },

  /** Событие скачивания от бэкенда. */
  onSetup(event) {
    // Время получения нужно экрану скачивания: если данные не приходят, он скажет об этом.
    set({ setupProgress: { ...get().setupProgress, [event.id]: { ...event, at: Date.now() } } });
    if (["done", "error", "cancelled"].includes(event.state)) actions.setupRefresh();
  },

  /** Этап ответа на вопрос от бэкенда. Время первой части нужно, чтобы оценить, сколько осталось. */
  onAskStage({ id, stage, part }) {
    const pending = get().asking[id];
    if (!pending) return;
    const at = Date.now();
    const firstPartAt = part?.[0] === 1 ? at : pending.firstPartAt;
    set({ asking: { ...get().asking, [id]: { ...pending, stage, part: part ?? null, firstPartAt, at, long: pending.long || Boolean(part) } } });
  },

  /** События очереди от бэкенда. */
  onState({ id, status, error }) {
    const state = get();
    const records = state.records.map((m) => (m.id === id ? { ...m, status, error } : m));
    const progress = { ...state.progress };
    if (status !== "processing") delete progress[id];
    set({ records, progress });
    if (state.selectedId === id) guard(() => loadCurrent(id));
    guard(refreshList);
  },

  onProgress({ id, stage, percent, device }) {
    set({ progress: { ...get().progress, [id]: { stage, percent, device } } });
  },

  refreshList: () => guard(refreshList),
};
