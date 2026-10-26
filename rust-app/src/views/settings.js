// Настройки: устройство, модель Whisper, модель LLM, диаризация. Каждое изменение сохраняется сразу.

import { h, clear } from "../ui.js";
import { icon } from "../icons.js";
import { api } from "../api.js";
import { get, set } from "../state.js";
import { actions, notify } from "../actions.js";

const WHISPER = [
  ["small", "Small", "около 0,5 ГБ, быстро, хватает для чёткой речи"],
  ["medium", "Medium", "около 1,5 ГБ, точнее на шуме и акцентах"],
  ["large-v3", "Large v3", "около 3 ГБ, самая точная, нужна видеокарта"],
];

const LLM = [
  ["gemma-4-12b", "Gemma 4 12B", "лучшие ответы, около 8 ГБ видеопамяти"],
  ["gemma-4-e4b", "Gemma 4 E4B", "лёгкая, для слабых компьютеров"],
];

const LANGUAGES = [
  ["ru", "Русский"],
  ["en", "Английский"],
  ["", "Определять автоматически"],
];

function segmented(options, value, onChange) {
  return h(
    "div.segmented",
    { role: "group" },
    options.map(([key, label]) =>
      h("button", { type: "button", "aria-pressed": String(key === value), onclick: () => onChange(key) }, label),
    ),
  );
}

function toggle(checked, label, onChange) {
  return h("button.switch", { type: "button", role: "switch", "aria-checked": String(checked), "aria-label": label, onclick: () => onChange(!checked) });
}

function select(options, value, onChange) {
  const el = h(
    "select.select",
    { onchange: (e) => onChange(e.target.value) },
    options.map(([key, label]) => h("option", { value: key, selected: key === value }, label)),
  );
  return el;
}

function row(title, hint, control) {
  return h("div.row", null,
    h("div.row__text", null, h("div.strong", null, title), hint && h("div.t-subtitle.muted", null, hint)),
    h("div.row__control", null, control),
  );
}

function llmKey(llm) {
  if (llm?.catalog) return llm.catalog;
  return "custom";
}

export function mountSettings(root) {
  clear(root).append(h("div.page", null, h("p.muted", null, "Загружаю настройки…")));

  let saved;
  let timer = 0;
  const flash = h("span.saved.t-subtitle", null, icon("check", 16), "Сохранено");

  async function save(patch) {
    const next = { ...get().settings, ...patch };
    set({ settings: next });
    paint();
    try {
      const confirmed = await api.setSettings(next);
      set({ settings: confirmed });
      flash.classList.add("saved--show");
      clearTimeout(timer);
      timer = setTimeout(() => flash.classList.remove("saved--show"), 1800);
    } catch (e) {
      notify(e?.message ?? e);
      set({ settings: saved });
      paint();
    }
  }

  function paint() {
    const s = get().settings;
    if (!s) return;
    saved = s;

    const whisperOptions = WHISPER.map(([k, name, hint]) => [k, `${name} — ${hint}`]);
    const llmOptions = LLM.map(([k, name, hint]) => [k, `${name} — ${hint}`]);
    const customLlm = s.llm?.ollama ? `Ollama: ${s.llm.ollama}` : s.llm?.file ? `Файл: ${String(s.llm.file).split(/[\\/]/).pop()}` : null;
    if (customLlm) llmOptions.push(["custom", customLlm]);

    const groups = [
      h("section.group", null,
        h("h2.group__title.t-title-20", null, "Расшифровка"),
        row("Устройство", "На чём считать расшифровку и ответы на вопросы",
          segmented([["auto", "Авто"], ["gpu_only", "Видеокарта"], ["cpu_only", "Процессор"]], s.device, (device) => save({ device }))),
        row("Модель Whisper", "Применяется к новым записям",
          select(whisperOptions, s.whisper_model, (whisper_model) => save({ whisper_model }))),
        row("Язык записи", null,
          select(LANGUAGES, s.language ?? "", (v) => save({ language: v || null }))),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, "Говорящие"),
        row("Определять говорящих", "Подписывает реплики. Обработка занимает чуть больше времени",
          toggle(s.diarize, "Определять говорящих", (diarize) => save({ diarize }))),
        ...(s.diarize
          ? [
              row("Число говорящих", "Если знаете точно, укажите: так аккуратнее",
                select([["", "Определить автоматически"], ...[1, 2, 3, 4, 5, 6, 7, 8].map((n) => [String(n), String(n)])], s.speakers ? String(s.speakers) : "",
                  (v) => save({ speakers: v ? Number(v) : null }))),
              row("Строгость различения", "Больше — голоса реже сливаются, но один человек может раздвоиться",
                h("div.row__control", null,
                  h("input.range-input", { type: "range", min: "0.5", max: "0.95", step: "0.05", value: String(s.diarize_threshold), "aria-label": "Строгость различения",
                    oninput: (e) => (e.target.nextElementSibling.textContent = Number(e.target.value).toFixed(2).replace(".", ",")),
                    onchange: (e) => save({ diarize_threshold: Number(e.target.value) }) }),
                  h("span.range-value.t-subtitle", null, s.diarize_threshold.toFixed(2).replace(".", ",")),
                )),
            ]
          : []),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, "Вопросы по записи"),
        row("Языковая модель", "Пишет ответы по найденным фразам. Скачивается при первом вопросе",
          select(llmOptions, llmKey(s.llm), (key) => key !== "custom" && save({ llm: { catalog: key } }))),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, "О программе"),
        row("Ваши данные", "Записи, расшифровки и вопросы остаются на этом компьютере. Из сети скачиваются только модели и библиотеки",
          h("span.chip.chip--green", null, icon("check", 14), "Всё локально")),
        row("Сторонние лицензии", "Компоненты, на которых работает программа",
          h("button.btn", { type: "button", onclick: () => api.openLicenses().catch((e) => notify(e?.message ?? e)) }, "Открыть")),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, "Модели и компоненты"),
        row("Скачивание и проверка", "Что уже установлено и что ещё можно скачать",
          h("button.btn", { type: "button", onclick: actions.setupOpen }, "Открыть")),
      ),
    ];

    clear(root).append(
      h("div.page", null,
        h("div.record-head", null, h("h1.t-title-24", null, "Настройки"), flash),
        h("div.settings", null, groups),
      ),
    );
  }

  (async () => {
    try {
      if (!get().settings) set({ settings: await api.getSettings() });
      paint();
    } catch (e) {
      notify(e?.message ?? e);
    }
  })();

  return { update() {}, destroy() { clearTimeout(timer); } };
}
