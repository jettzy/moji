// Экран первого запуска: что нужно скачать, сколько это весит и ход скачивания.

import { h, clear, formatBytes } from "../ui.js";
import { icon } from "../icons.js";
import { get } from "../state.js";
import { actions } from "../actions.js";
import { seregaGentle } from "../../../serega/serega-gentle/assets/waapi/serega-gentle.js";
import "../../../serega/serega-gentle/assets/waapi/serega-gentle.css";

const ICON = { whisper: "musical-note", cuda: "microchip", diarize: "person", search: "magnifying-glass", llama: "chat-bubbles", llm: "sparkles" };

const choiceKey = (choice) => JSON.stringify(choice);

export function mountSetup(root) {
  let selected = new Set();
  let initialised = false;
  let animation;
  const rows = new Map();

  const subtitle = h("p.muted", null, "Всё скачивается один раз и потом работает без интернета. Записи остаются на этом компьютере.");
  const title = h("h1.t-title-32", null, "Подготовка к работе");
  const list = h("div.setup-list");
  const summary = h("span.t-subtitle.muted");
  const actionsBox = h("div.setup-actions");
  const note = h("div.setup-note.t-subtitle");

  clear(root).append(
    h("div.page", null,
      h("div.hero", null, title, subtitle),
      note,
      list,
      h("div.setup-footer", null, summary, actionsBox),
    ),
  );
  animation = seregaGentle(title, { phrases: ["Подготовка к работе"] });

  function progressOf(id) {
    return get().setupProgress[id];
  }

  function rowProgressText(c, p) {
    if (!p) return "";
    if (p.state === "error") {
      const text = p.error ?? "Не удалось скачать.";
      // Остаток файла сохраняется: после сбоя связи скачивание идёт дальше, а не заново.
      return /места на диске/.test(text) ? text : `${text} Нажмите «Скачать»: загрузка продолжится с места обрыва.`;
    }
    if (p.state === "cancelled") return "Скачивание остановлено. Продолжится с того же места.";
    if (!c.measurable) return "Скачиваю…";
    const percent = p.total ? Math.min(100, Math.floor((p.done / p.total) * 100)) : 0;
    return `${formatBytes(p.done)} из ${formatBytes(p.total)} · ${percent}%`;
  }

  function buildRow(c, status) {
    const installing = status.installing;
    const checked = selected.has(c.id);
    const box = h("input", {
      type: "checkbox",
      className: "check",
      checked,
      disabled: c.installed || installing,
      "aria-label": c.title,
      onchange: (e) => {
        if (e.target.checked) selected.add(c.id);
        else selected.delete(c.id);
        patch();
      },
    });

    const right = c.installed
      ? h("span.chip.chip--green", null, icon("check", 14), "Установлено")
      : h("span.chip", null, c.size ? formatBytes(c.size) : "Уже на компьютере");

    const bar = h("div.progress", null, h("div.progress__bar"));
    const text = h("div.t-subtitle.muted.setup-row__progress");
    const extra = [];

    if (c.id === "llm" && !c.installed && status.llm_options.length > 1) {
      const current = choiceKey(get().settings?.llm);
      extra.push(
        h("select.select.setup-row__select", {
          disabled: installing,
          "aria-label": "Языковая модель",
          onchange: (e) => actions.chooseLlm(JSON.parse(e.target.value)),
        },
          status.llm_options.map((o) =>
            h("option", { value: choiceKey(o.choice), selected: choiceKey(o.choice) === current },
              `${o.title} · ${o.available ? "уже есть" : formatBytes(o.size)}`),
          ),
        ),
      );
    }

    const el = h("label.setup-row" + (c.installed ? ".setup-row--done" : ""), null,
      box,
      h("span.setup-row__icon", null, icon(c.installed ? "check-circle" : ICON[c.id] ?? "file", 22)),
      h("span.setup-row__body", null,
        h("span.setup-row__title", null, c.title, c.required && !c.installed && h("span.chip.chip--blue", null, "Нужно для работы")),
        h("span.t-subtitle.muted", null, c.description),
        ...extra,
        bar,
        text,
      ),
      right,
    );
    rows.set(c.id, { el, bar, text, box, c });
    return el;
  }

  function render() {
    const status = get().setup;
    if (!status) return;
    if (!initialised) {
      selected = new Set(status.components.filter((c) => !c.installed).map((c) => c.id));
      initialised = true;
    }
    rows.clear();
    clear(list).append(...status.components.map((c) => buildRow(c, status)));
    note.replaceChildren();
    if (!status.ffmpeg_found) {
      note.append(
        h("div.setup-warn", null, icon("exclamation", 18),
          h("span", null, "Не найден ffmpeg: без него нельзя читать звук. Положите ffmpeg.exe рядом с приложением или добавьте его в PATH, потом перезапустите приложение.")),
      );
    }
    patch();
  }

  function patch() {
    const status = get().setup;
    if (!status) return;
    let bytes = 0;
    let count = 0;
    for (const { c, bar, text, el, box } of rows.values()) {
      const p = progressOf(c.id);
      const active = p && (p.state === "start" || p.state === "progress");
      const fill = bar.firstElementChild;
      bar.hidden = !active;
      bar.classList.toggle("progress--indeterminate", Boolean(active && (!c.measurable || !p.total)));
      if (active && c.measurable && p.total) fill.style.width = `${Math.min(100, (p.done / p.total) * 100)}%`;
      text.textContent = c.installed ? "" : rowProgressText(c, p);
      text.classList.toggle("setup-row__progress--error", p?.state === "error");
      el.classList.toggle("setup-row--active", Boolean(active));
      box.checked = selected.has(c.id) || Boolean(active);
      if (!c.installed && selected.has(c.id)) {
        bytes += c.size;
        count += 1;
      }
    }

    const requiredMissing = status.components.some((c) => c.required && !c.installed);
    summary.textContent = status.installing
      ? "Идёт скачивание. Окно можно не закрывать, остановить можно в любой момент."
      : count
        ? `Выбрано: ${count} · ${formatBytes(bytes)}`
        : requiredMissing
          ? "Выберите хотя бы распознавание речи."
          : "Всё нужное установлено.";

    clear(actionsBox);
    if (status.installing) {
      actionsBox.append(h("button.btn", { type: "button", onclick: actions.setupCancel }, "Остановить"));
    } else {
      if (count) {
        actionsBox.append(h("button.btn.btn--primary", { type: "button", onclick: () => actions.setupInstall([...selected]) }, icon("download", 18), "Скачать"));
      }
      actionsBox.append(
        requiredMissing
          ? h("button.btn", { type: "button", onclick: actions.home }, "Пропустить")
          : h("button.btn" + (count ? "" : ".btn--primary"), { type: "button", onclick: actions.home }, count ? "Позже" : "Готово"),
      );
    }
  }

  render();
  actions.setupRefresh();

  return {
    update(keys = []) {
      if (keys.includes("setup")) render();
      else patch();
    },
    destroy() {
      animation?.destroy();
    },
  };
}
