// Настройки: оформление, устройство, модель Whisper, модель LLM, диаризация. Каждое изменение сохраняется сразу.

import { h, clear, fileName, row } from "../ui.js";
import { icon } from "../icons.js";
import { api, pickGguf } from "../api.js";
import { get, set } from "../state.js";
import { actions, notify } from "../actions.js";
import { dropdown, slider } from "../controls.js";
import { T } from "../strings.js";
import { getTheme, setTheme, THEMES } from "../theme.js";
import { createStorageGroup } from "./storage.js";
import { createWhisperModels } from "./whisper.js";

const LANGUAGES = [
  ["ru", T.settings.language.ru],
  ["en", T.settings.language.en],
  ["", T.settings.language.auto],
];

/** Группа кнопок «одна из». Выбор отмечается на месте, без перерисовки экрана: фокус остаётся на кнопке. */
function segmented(options, value, onChange, label) {
  const buttons = options.map(([key, text]) =>
    h("button", {
      type: "button",
      "aria-pressed": String(key === value),
      onclick: () => {
        buttons.forEach((b, i) => b.setAttribute("aria-pressed", String(options[i][0] === key)));
        onChange(key);
      },
    }, text),
  );
  return h("div.segmented", { role: "group", "aria-label": label }, buttons);
}

function toggle(checked, label, onChange) {
  return h("button.switch", { type: "button", role: "switch", "aria-checked": String(checked), "aria-label": label, onclick: () => onChange(!checked) });
}

/** Ключ варианта модели: сам выбор в виде JSON, как его хранят настройки и отдаёт бэкенд. */
const choiceKey = (choice) => JSON.stringify(choice);
const FILE_KEY = "__file__";

/** Варианты списка моделей: найденные на компьютере и из каталога, текущий свой файл и «Свой файл…». */
function llmChoices(s, found) {
  const t = T.settings.llm;
  const out = found.map((o) => [choiceKey(o.choice), o.title, o.description + (o.available ? "" : ` ${t.notDownloaded}`)]);
  const current = choiceKey(s.llm);
  if (!out.some(([key]) => key === current)) {
    const text = s.llm?.file ? t.file(fileName(s.llm.file)) : s.llm?.ollama ? t.ollama(s.llm.ollama) : String(current);
    out.unshift([current, text, s.llm?.file ? t.fileHint : ""]);
  }
  out.push([FILE_KEY, t.fileOption, t.fileOptionHint]);
  return out;
}

export function mountSettings(root) {
  clear(root).append(h("div.page", null, h("p.muted", null, T.settings.loading)));

  let saved;
  let timer = 0;
  /** Раздел «Хранилище» создаётся один раз: его данные грузятся с диска, перерисовка настроек их не сбрасывает. */
  const storage = createStorageGroup();
  /** Модели Whisper: тоже создаются один раз, их ход скачивания обновляется на месте. */
  const whisper = createWhisperModels({
    onChoose: async (whisper_model) => {
      await save({ whisper_model });
      whisper.update();
      // Обязательная модель на экране подготовки зависит от выбора: обновляем состав.
      actions.setupRefresh();
    },
  });
  /** Варианты языковой модели от бэкенда (Ollama на компьютере и каталог). */
  let foundModels = [];
  /** Видеокарта отключена после аварии прошлой расшифровки. */
  let gpuBlocked = false;
  const flash = h("span.saved.t-subtitle", { role: "status" }, icon("check", 16), T.settings.saved);

  /**
   * Сохраняет изменение. Экран перерисовывается только когда меняется состав строк
   * (переключатель говорящих), иначе фокус ползунка и списков сбрасывался бы после каждого шага.
   */
  async function save(patch, { repaint = false } = {}) {
    const next = { ...get().settings, ...patch };
    set({ settings: next });
    if (repaint) paint();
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

  async function copyReport() {
    try {
      await navigator.clipboard.writeText(await api.diagnosticsReport());
      notify(T.settings.diagnostics.report.copied);
    } catch (e) {
      notify(e?.message ?? e);
    }
  }

  async function reenableGpu() {
    try {
      await api.diagnosticsReenableGpu();
      gpuBlocked = false;
      notify(T.settings.diagnostics.gpu.enabled);
      paint();
    } catch (e) {
      notify(e?.message ?? e);
    }
  }

  /** Выбор модели: из списка или «Свой файл GGUF…» через диалог. */
  async function chooseLlm(key) {
    if (key !== FILE_KEY) return save({ llm: JSON.parse(key) }, { repaint: true });
    try {
      const path = await pickGguf();
      if (path) return save({ llm: { file: path } }, { repaint: true });
    } catch (e) {
      notify(e?.message ?? e);
    }
    paint();
  }

  function paint() {
    const s = get().settings;
    if (!s) return;
    saved = s;
    const t = T.settings;

    const llmOptions = llmChoices(s, foundModels);
    const llmHint = llmOptions.find(([key]) => key === choiceKey(s.llm))?.[2] || t.llm.hint;

    const groups = [
      h("section.group", null,
        h("h2.group__title.t-title-20", null, t.groups.look),
        row(t.theme.label, t.theme.hint,
          segmented(THEMES.map((k) => [k, t.theme[k]]), getTheme(), setTheme, t.theme.label)),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, t.groups.transcribe),
        row(t.device.label, t.device.hint,
          segmented([["auto", t.device.auto], ["gpu_only", t.device.gpu], ["cpu_only", t.device.cpu]], s.device, (device) => save({ device }), t.device.label)),
        h("div.row.row--stack", null,
          h("div.models__head", null,
            h("div.row__text", null, h("div.strong", null, t.whisper.label), h("div.t-subtitle.muted", null, t.whisper.hint)),
            whisper.action),
          whisper.el),
        row(t.language.label, null,
          dropdown({ options: LANGUAGES, value: s.language ?? "", label: t.language.label, onChange: (v) => save({ language: v || null }) })),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, t.groups.speakers),
        row(t.diarize.label, t.diarize.hint,
          toggle(s.diarize, t.diarize.label, (diarize) => save({ diarize }, { repaint: true }))),
        ...(s.diarize
          ? [
              row(t.speakersCount.label, t.speakersCount.hint,
                dropdown({
                  options: [["", t.speakersCount.auto], ...[1, 2, 3, 4, 5, 6, 7, 8].map((n) => [String(n), String(n)])],
                  value: s.speakers ? String(s.speakers) : "",
                  label: t.speakersCount.label,
                  onChange: (v) => save({ speakers: v ? Number(v) : null }),
                })),
              row(t.threshold.label, t.threshold.hint,
                slider({ min: 0.5, max: 0.95, step: 0.05, value: s.diarize_threshold, label: t.threshold.label,
                  format: (v) => v.toFixed(2).replace(".", ","), onChange: (diarize_threshold) => save({ diarize_threshold }) })),
            ]
          : []),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, t.groups.ask),
        row(t.llm.label, llmHint,
          dropdown({ options: llmOptions, value: choiceKey(s.llm), label: t.llm.label, onChange: chooseLlm })),
      ),
      storage.el,
      h("section.group", null,
        h("h2.group__title.t-title-20", null, t.groups.about),
        row(t.privacy.label, t.privacy.hint, h("span.chip.chip--green", null, icon("check", 16), t.privacy.chip)),
        row(t.licenses.label, t.licenses.hint,
          h("button.btn", { type: "button", onclick: () => api.openLicenses().catch((e) => notify(e?.message ?? e)) }, t.licenses.open)),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, t.groups.diagnostics),
        row(t.diagnostics.debug.label, t.diagnostics.debug.hint,
          toggle(Boolean(s.debug), t.diagnostics.debug.label, (debug) => save({ debug }, { repaint: true }))),
        ...(gpuBlocked
          ? [row(t.diagnostics.gpu.label, t.diagnostics.gpu.hint,
              h("button.btn", { type: "button", onclick: reenableGpu }, t.diagnostics.gpu.enable))]
          : []),
        row(t.diagnostics.report.label, t.diagnostics.report.hint,
          h("button.btn", { type: "button", onclick: copyReport }, t.diagnostics.report.copy)),
        row(t.diagnostics.log.label, t.diagnostics.log.hint,
          h("button.btn", { type: "button", onclick: () => api.openLogFolder().catch((e) => notify(e?.message ?? e)) }, t.diagnostics.log.open)),
      ),
      h("section.group", null,
        h("h2.group__title.t-title-20", null, t.groups.models),
        row(t.components.label, t.components.hint,
          h("button.btn", { type: "button", onclick: actions.setupOpen }, t.components.open)),
      ),
    ];

    clear(root).append(
      h("div.page", null,
        h("div.record-head", null, h("h1.t-title-24", null, t.title), flash),
        h("div.settings", null, groups),
      ),
    );
  }

  (async () => {
    try {
      if (!get().settings) set({ settings: await api.getSettings() });
      paint();
      // Список моделей приходит от бэкенда (Ollama читается с диска), поэтому показываем экран сразу, а список дополняем.
      foundModels = (await api.setupStatus()).llm_options ?? [];
      gpuBlocked = (await api.diagnosticsStatus()).gpu_blocked;
      paint();
    } catch (e) {
      notify(e?.message ?? e);
    }
  })();

  return {
    update(keys = []) {
      if (keys.includes("setup") || keys.includes("setupProgress")) whisper.update();
    },
    destroy() { clearTimeout(timer); },
  };
}
