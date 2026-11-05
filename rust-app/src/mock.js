// Заглушка бэкенда для просмотра интерфейса в браузере (без Tauri). Данные вымышленные.

const now = Math.floor(Date.now() / 1000);
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

const SEGMENTS = [
  [0, 6200, 0, "Коллеги, начинаем. Сегодня у нас три вопроса: сроки релиза, бюджет на тестирование и план на следующий квартал."],
  [6200, 14800, 1, "По срокам: бэкенд готов, остались интеграция с платёжным шлюзом и финальная проверка на стенде. Рассчитываем закончить к четвергу."],
  [14800, 21000, 0, "Хорошо. А что с мобильным клиентом? Он не блокирует релиз?"],
  [21000, 33500, 2, "Не блокирует. Мы выпустим его на неделю позже, чтобы успеть исправить две критичные ошибки, которые нашли тестировщики."],
  [33500, 41200, 1, "Я бы не откладывал. Если выпустим вместе, у пользователей будет единая версия, и поддержке будет проще."],
  [41200, 52800, 2, "Понимаю, но риск слишком большой. Одна из ошибок ломает вход по биометрии на старых телефонах, таких устройств почти пятая часть."],
  [52800, 60400, 0, "Давайте так: веб выпускаем в четверг, мобильный через неделю, и предупреждаем пользователей заранее."],
  [60400, 71000, 0, "Теперь бюджет. На тестирование просим дополнительно триста тысяч, из них половина уйдёт на устройства для лаборатории."],
  [71000, 80500, 1, "Согласен с суммой. Предлагаю закупить устройства сразу, пока нет скидочного периода у поставщика."],
  [80500, 90000, 0, "Решено. Записываю: закупка до конца месяца, ответственный — Игорь. Переходим к плану на квартал."],
];

const records = [
  { id: "r1", name: "Планёрка по релизу.m4a", status: "processing", created_at: now - 120, model: "small", language: "ru", duration_sec: 1840 },
  { id: "r2", name: "Интервью с заказчиком.wav", status: "queued", created_at: now - 90, model: "small", language: "ru", duration_sec: 3125 },
  { id: "r3", name: "Совещание по релизу.mp3", status: "done", created_at: now - 3600 * 5, model: "small", language: "ru", duration_sec: 90.5, speakers: 3 },
  { id: "r4", name: "Лекция. Основы акустики.m4a", status: "done", created_at: now - 86400 * 2, model: "medium", language: "ru", duration_sec: 2710, speakers: null },
  { id: "r5", name: "Звонок поддержки 14.10.ogg", status: "error", created_at: now - 86400 * 9, model: "small", language: "ru", duration_sec: null, error: "Не удалось прочитать звук: файл повреждён или обрезан." },
  { id: "r6", name: "Заметка в дороге.m4a", status: "interrupted", created_at: now - 86400 * 12, model: "small", language: "ru", duration_sec: 412 },
].map((m) => ({ schema: 3, error: null, speakers: null, speaker_names: [], ...m }));

let gpuBlocked = new URLSearchParams(window.location.search).has("gpu-blocked");
let settings = {
  debug: false,
  whisper_model: "small",
  language: "ru",
  device: "auto",
  diarize: true,
  speakers: null,
  diarize_threshold: 0.85,
  llm: { catalog: "gemma-4-e4b" },
};

const listeners = { state: new Set(), progress: new Set(), setup: new Set(), ask_stage: new Set(), storage_move: new Set() };
export function listen(name, fn) {
  listeners[name].add(fn);
  return () => listeners[name].delete(fn);
}
const askCancelled = new Set();
let moveCancelled = false;
const location = { path: "C:\\Users\\user\\AppData\\Local\\com.arx.rust-app", default_path: "C:\\Users\\user\\AppData\\Local\\com.arx.rust-app" };
const storageItems = [
  { id: "records", group: "records", title: "Записи и расшифровки", bytes: 412 * 1_000_000, removable: false, in_use: false },
  { id: "whisper:small", group: "models", title: "Whisper small", bytes: 488 * 1_000_000, removable: true, in_use: true },
  { id: "whisper:medium", group: "models", title: "Whisper medium", bytes: 1534 * 1_000_000, removable: true, in_use: false },
  { id: "llm:gemma-4-E4B-it-qat-UD-Q4_K_XL.gguf", group: "models", title: "Языковая модель Gemma 4 E4B", bytes: 4216 * 1_000_000, removable: true, in_use: false },
  { id: "diarize", group: "models", title: "Определение говорящих", bytes: 34 * 1_000_000, removable: true, in_use: false },
  { id: "search", group: "models", title: "Смысловой поиск", bytes: 240 * 1_000_000, removable: true, in_use: false },
  { id: "llama", group: "engine", title: "Движок языковой модели", bytes: 165 * 1_000_000, removable: true, in_use: false },
  { id: "cuda", group: "engine", title: "Библиотеки CUDA", bytes: 424 * 1_000_000, removable: true, in_use: false },
];
const emit = (name, payload) => listeners[name].forEach((fn) => fn(payload));


// ---- первый запуск: компоненты и имитация скачивания ----
const MB = 1_000_000;
const components = [
  { id: "whisper:small", title: "Распознавание речи, Whisper small", size: 488 * MB, installed: false, measurable: true },
  { id: "whisper:medium", title: "Распознавание речи, Whisper medium", size: 1534 * MB, installed: false, measurable: true },
  { id: "whisper:large-v3", title: "Распознавание речи, Whisper large-v3", size: 3095 * MB, installed: false, measurable: true },
  { id: "cuda", title: "Библиотеки CUDA для видеокарты", description: "Ускоряют расшифровку и ответы на видеокарте NVIDIA. Без них всё считается на процессоре, заметно медленнее.", size: 424 * MB, installed: false, required: false, measurable: true },
  { id: "diarize", title: "Определение говорящих", description: "Подписывает реплики по участникам разговора.", size: 34 * MB, installed: false, required: false, measurable: true },
  { id: "search", title: "Смысловой поиск", description: "Находит в записи фразы по смыслу, а не только по точным словам.", size: 240 * MB, installed: false, required: false, measurable: false },
  { id: "llama", title: "Движок языковой модели", description: "Запускает модель, которая пишет ответы. Видеокарта NVIDIA ускорит ответы.", size: 165 * MB, installed: false, required: false, measurable: true },
  { id: "llm", title: "Языковая модель, Gemma 4 12B", description: "Пишет ответы на вопросы по записи. Без неё ответы собираются из найденных фраз.", size: 6716 * MB, installed: false, required: false, measurable: true },
];
const llmOptions = [
  { choice: { ollama: "gemma4:12b" }, title: "gemma4:12b (из Ollama)", description: "Уже скачана на этом компьютере.", size: 8100 * MB, available: true },
  { choice: { catalog: "gemma-4-12b" }, title: "Gemma 4 12B", description: "Лучшие ответы по-русски. Нужно около 8 ГБ видеопамяти.", size: 6716 * MB, available: false },
  { choice: { catalog: "gemma-4-e4b" }, title: "Gemma 4 E4B", description: "Лёгкая и быстрая, но попроще: ответы менее точные, на длинных записях возможны пропуски.", size: 4216 * MB, available: false },
];
let installing = false;
let droppedOnce = false;
let cancelSetup = false;

/** Модели Whisper, как у бэкенда: порядок постоянный, выбранная обязательна. */
const QUALITY = {
  small: "Быстрая, хватает для чёткой речи.",
  medium: "Точнее на шуме и акцентах, медленнее small.",
  "large-v3": "Самая точная, нужна видеокарта.",
};
function whisperComponents() {
  for (const c of components.filter((x) => x.id.startsWith("whisper:"))) {
    const name = c.id.split(":")[1];
    const chosen = name === settings.whisper_model;
    c.required = chosen;
    c.description = `${QUALITY[name]} ${chosen ? "Выбрана для расшифровки, без неё записи не расшифруются." : "Можно скачать заранее и переключаться без ожидания."}`;
  }
}

function llmComponent() {
  const picked = llmOptions.find((o) => JSON.stringify(o.choice) === JSON.stringify(settings.llm)) ?? llmOptions[1];
  const c = components.find((x) => x.id === "llm");
  c.title = `Языковая модель, ${picked.title}`;
  c.size = picked.available ? 0 : picked.size;
  c.installed = picked.available || c.installed;
}

async function mockInstall(ids) {
  installing = true;
  cancelSetup = false;
  const order = (id) => ["whisper", "cuda", "diarize", "search", "llama", "llm"].indexOf(id.split(":")[0]);
  for (const c of components.filter((x) => ids.includes(x.id)).sort((a, b) => order(a.id) - order(b.id))) {
    if (c.installed) continue;
    const total = c.size;
    emit("setup", { id: c.id, state: "start", done: 0, total, error: null });
    for (let done = 0; done < total; done += Math.max(total / 60, 1)) {
      await wait(c.measurable ? 90 : 60);
      if (cancelSetup) {
        emit("setup", { id: c.id, state: "cancelled", done, total, error: null });
        installing = false;
        return;
      }
      emit("setup", { id: c.id, state: "progress", done: c.measurable ? done : 0, total: c.measurable ? total : 0, error: null });
      // Один раз за сеанс «обрывается связь»: так видно уведомление на экране скачивания.
      if (c.measurable && !droppedOnce && done > total * 0.4) {
        droppedOnce = true;
        emit("setup", { id: c.id, state: "retry", done, total, error: null, retry: { attempt: 1, attempts: 5, wait_s: 2 } });
        await wait(3500);
      }
    }
    c.installed = true;
    emit("setup", { id: c.id, state: "done", done: total, total, error: null });
  }
  installing = false;
}

// Ход обработки первой записи: этапы идут по очереди, после конца запись «готова».
const STAGES = ["decoding", "transcribing", "diarizing", "saving"];
let tick = 0;
setInterval(() => {
  const r = records.find((x) => x.id === "r1");
  if (!r || r.status !== "processing") return;
  tick += 1;
  const total = 160;
  const pos = Math.min(tick / total, 0.999);
  const stage = pos < 0.04 ? 0 : pos < 0.8 ? 1 : pos < 0.95 ? 2 : 3;
  const bounds = [[0, 0.04], [0.04, 0.8], [0.8, 0.95], [0.95, 1]][stage];
  const percent = Math.round(((pos - bounds[0]) / (bounds[1] - bounds[0])) * 100);
  emit("progress", { id: "r1", stage: STAGES[stage], percent, device: "gpu" });
  if (tick >= total) {
    r.status = "done";
    r.speakers = 2;
    emit("state", { id: "r1", status: "done", error: null });
    const q = records.find((x) => x.id === "r2");
    q.status = "processing";
    emit("state", { id: "r2", status: "processing", error: null });
    tick = 0;
  }
}, 250);

/** Расшифровки, где говорящих правили вручную или определяли заново. */
const edited = {};
function segmentsOf(id) {
  if (edited[id]) return edited[id].map((s) => ({ ...s }));
  const withSpeakers = id === "r3" || id === "r1";
  return (withSpeakers ? SEGMENTS : SEGMENTS.slice(0, 6)).map(([start_ms, end_ms, speaker, text]) =>
    withSpeakers ? { start_ms, end_ms, speaker, text } : { start_ms, end_ms, text },
  );
}

const find = (id) => {
  const r = records.find((x) => x.id === id);
  if (!r) throw "Запись не найдена.";
  return r;
};

const handlers = {
  async list() {
    await wait(120);
    return [...records].sort((a, b) => b.created_at - a.created_at);
  },
  async get({ id }) {
    await wait(120);
    const meta = find(id);
    if (meta.status !== "done") return { meta, transcript: null };
    return { meta, transcript: { language: "ru", segments: segmentsOf(id) } };
  },
  async edit_speakers({ id, edit }) {
    await wait(150);
    const meta = find(id);
    const segs = segmentsOf(id);
    const count = Math.max(-1, ...segs.map((s) => s.speaker ?? -1)) + 1;
    const names = [...meta.speaker_names];
    if (edit.kind === "merge") {
      if (edit.from === edit.into || edit.from >= count || edit.into >= count) throw new Error("Таких говорящих в записи нет.");
      if (!names[edit.into] && names[edit.from]) names[edit.into] = names[edit.from];
      segs.forEach((s) => { if (s.speaker === edit.from) s.speaker = edit.into; });
    } else {
      if (edit.speaker > count) throw new Error("Таких говорящих в записи нет.");
      segs.forEach((s) => {
        const mid = (s.start_ms + s.end_ms) / 2;
        if (mid >= edit.start_ms && mid < edit.end_ms) s.speaker = edit.speaker;
      });
    }
    // Номера по порядку появления, имена переезжают за говорящими (как в бэкенде).
    const order = [];
    for (const s of segs) {
      if (s.speaker == null) continue;
      if (!order.includes(s.speaker)) order.push(s.speaker);
      s.speaker = order.indexOf(s.speaker);
    }
    meta.speaker_names = order.map((old) => names[old] ?? "");
    while (meta.speaker_names.at(-1) === "") meta.speaker_names.pop();
    meta.speakers = order.length;
    edited[id] = segs;
    return { meta: { ...meta }, transcript: { language: "ru", segments: segs } };
  },
  async rediarize({ id, speakers }) {
    await wait(1500);
    const meta = find(id);
    const n = speakers ?? 3;
    edited[id] = SEGMENTS.map(([start_ms, end_ms, speaker, text]) => ({ start_ms, end_ms, text, speaker: Math.min(speaker, n - 1) }));
    meta.speakers = n;
    meta.speaker_names = [];
    return { meta: { ...meta }, transcript: { language: "ru", segments: edited[id] } };
  },
  async upload({ path }) {
    await wait(200);
    const meta = {
      schema: 2,
      id: "n" + Date.now(),
      name: String(path).split(/[\\/]/).pop(),
      status: "queued",
      created_at: Math.floor(Date.now() / 1000),
      model: settings.whisper_model,
      language: settings.language,
      duration_sec: null,
      error: null,
      speakers: null,
    };
    records.unshift(meta);
    return meta;
  },
  async get_chat({ id }) {
    try {
      return JSON.parse(localStorage.getItem(`mock-chat-${id}`) ?? "[]");
    } catch {
      return [];
    }
  },
  async save_chat({ id, messages }) {
    try {
      localStorage.setItem(`mock-chat-${id}`, JSON.stringify(messages));
    } catch {
      // Заглушка: без хранилища история живёт до закрытия вкладки.
    }
  },
  async rename_record({ id, name }) {
    const r = find(id);
    const next = String(name).split(/\s+/).filter(Boolean).join(" ");
    if (!next) throw new Error("Название не может быть пустым.");
    r.name = next;
    return { ...r };
  },
  async delete({ id }) {
    records.splice(records.indexOf(find(id)), 1);
  },
  async retry({ id }) {
    const r = find(id);
    r.status = "queued";
    r.error = null;
    emit("state", { id, status: "queued", error: null });
    await wait(1500);
    r.status = "done";
    emit("state", { id, status: "done", error: null });
  },
  async cancel({ id }) {
    find(id).status = "interrupted";
    emit("state", { id, status: "interrupted", error: null });
  },
  async storage_usage() {
    const items = storageItems.map((i) => ({ ...i }));
    return { root: location.path, total_bytes: items.reduce((n, i) => n + i.bytes, 0), free_bytes: 118_000_000_000, items };
  },
  async delete_storage_item({ id }) {
    await wait(300);
    const at = storageItems.findIndex((i) => i.id === id);
    if (at < 0 || !storageItems[at].removable) throw new Error("Этот элемент удалить нельзя.");
    return storageItems.splice(at, 1)[0].bytes;
  },
  async data_location() {
    return { ...location, custom: location.path !== location.default_path, env_override: false };
  },
  async move_data({ dest }) {
    moveCancelled = false;
    const total = storageItems.reduce((n, i) => n + i.bytes, 0);
    for (let p = 0; p <= 100; p += 5) {
      emit("storage_move", { done: Math.round((total * p) / 100), total });
      await wait(150);
      if (moveCancelled) throw new Error("Перенос отменён.");
    }
    location.path = dest ?? location.default_path;
    return [];
  },
  async cancel_move() {
    moveCancelled = true;
  },
  async restart_app() {
    window.location.reload();
  },
  async cancel_ask({ id }) {
    askCancelled.add(id);
  },
  async ask({ id, question }) {
    askCancelled.delete(id);
    find(id);
    // Этапы ответа, как у настоящего бэкенда: поиск, запуск модели, чтение или ответ.
    const general = /о чём|о чем|кратко|итог|решени|перескаж/i.test(question);
    const stages = general ? ["starting_model", "reading"] : ["searching", "starting_model", "answering"];
    for (const stage of stages) {
      // Длинную запись «читают» по частям: три части с паузой, чтобы был виден ход и оценка времени.
      const parts = stage === "reading" ? [[1, 3], [2, 3], [3, 3]] : [null];
      for (const part of parts) {
        emit("ask_stage", { id, stage, part });
        await wait(part ? 1500 : 900);
        if (askCancelled.has(id)) throw new Error("Ответ остановлен.");
      }
    }
    if (/деньг|бюджет|стоим|сумм|трист/i.test(question)) {
      return {
        text: "На тестирование просят дополнительно 300 тысяч рублей, половина уйдёт на устройства для лаборатории. Закупку решили сделать до конца месяца, ответственный — Игорь.",
        source: "llm",
        llm_error: null,
        llm_device: "gpu",
        hits: [
          { start_ms: 60400, end_ms: 71000, text: SEGMENTS[7][3], score: 0.82, speaker: 0 },
          { start_ms: 80500, end_ms: 90000, text: SEGMENTS[9][3], score: 0.61, speaker: 0 },
        ],
      };
    }
    if (/о чём|о чем|кратко|итог|решени|перескаж/i.test(question)) {
      return {
        text: "В записи обсуждали релиз и бюджет на тестирование.\n\n• Бэкенд готов, веб выпускают в четверг.\n• Мобильный клиент выйдет на неделю позже из-за двух критичных ошибок.\n• На тестирование просят ещё 300 тысяч, устройства закупят до конца месяца.",
        source: "llm", llm_error: null, llm_device: "gpu", general: true,
        hits: [
          { start_ms: 6200, end_ms: 14800, text: "Сроки: веб в четверг", score: 1, speaker: 1 },
          { start_ms: 21000, end_ms: 33500, text: "Мобильный клиент задерживается", score: 1, speaker: 2 },
          { start_ms: 60400, end_ms: 71000, text: "Бюджет на тестирование", score: 1, speaker: 0 },
        ],
      };
    }
    return {
      text: "В записи нашлось несколько подходящих фраз. Выше всего оценён фрагмент про сроки: веб выпускают в четверг, мобильный клиент — через неделю.",
      source: "extractive",
      llm_error: "Языковая модель не запущена: ответ собран из найденных фраз.",
      llm_device: null,
      hits: [
        { start_ms: 52800, end_ms: 60400, text: SEGMENTS[6][3], score: 0.74, speaker: 0 },
        { start_ms: 6200, end_ms: 14800, text: SEGMENTS[1][3], score: 0.58, speaker: 1 },
      ],
    };
  },
  async clip({ id, startMs, dest }) {
    await wait(500);
    if (dest) return dest;
    return `C:\\Users\\user\\AppData\\Local\\transcribe\\data\\${id}\\clip-${startMs}.mp3`;
  },
  async set_speaker_names({ id, names }) {
    const m = records.find((r) => r.id === id);
    m.speaker_names = names.map((n) => n.trim());
    while (m.speaker_names.at(-1) === "") m.speaker_names.pop();
    return { ...m };
  },
  async export_transcript({ dest }) {
    return dest;
  },
  async transcript_txt() {
    return SEGMENTS.map(([, , sp, t]) => `[${sp + 1}] ${t}`).join("\n");
  },
  async diagnostics_status() {
    return { gpu_build: true, gpu_loaded: true, gpu_blocked: gpuBlocked };
  },
  async diagnostics_report() {
    return "Расшифровка 0.1.0 (заглушка)\nВидеокарта: сборка с CUDA — да";
  },
  async diagnostics_reenable_gpu() {
    gpuBlocked = false;
  },
  async open_log_folder() {
    throw "В браузере папка с журналом не открывается.";
  },
  async open_licenses() {
    throw "В браузере файл с лицензиями не открывается.";
  },
  async setup_status() {
    whisperComponents();
    llmComponent();
    return { components: structuredClone(components), ffmpeg_found: true, llm_options: structuredClone(llmOptions), installing };
  },
  async setup_install({ ids }) {
    await mockInstall(ids);
  },
  async setup_cancel() {
    cancelSetup = true;
  },
  async get_settings() {
    return structuredClone(settings);
  },
  async set_settings({ settings: next }) {
    if (next.llm?.file && !/\.gguf$/i.test(next.llm.file)) throw new Error("нужен файл модели в формате GGUF (расширение .gguf)");
    settings = structuredClone(next);
    return structuredClone(settings);
  },
};

export async function invoke(cmd, args = {}) {
  const fn = handlers[cmd];
  if (!fn) throw `Команда ${cmd} не поддержана заглушкой.`;
  return fn(args);
}
