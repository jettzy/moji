// Модели Whisper в настройках: какая используется, какие скачаны, скачивание нескольких сразу (PLAN N1).
// Раньше модель выбиралась здесь, а скачивалась на отдельном экране и только одна.

import { h, clear, formatBytes } from "../ui.js";
import { icon } from "../icons.js";
import { get } from "../state.js";
import { actions } from "../actions.js";
import { T } from "../strings.js";

const NAMES = Object.keys(T.settings.whisper.options);
const idOf = (name) => `whisper:${name}`;

/** Прогресс компонента для подписи строки: «120 МБ из 1,5 ГБ · 8%» или текст ошибки. */
function progressText(p) {
  if (!p) return "";
  if (p.state === "error") return p.error ?? T.setup.downloadFailed;
  if (p.state === "cancelled") return T.setup.cancelled;
  if (p.state === "retry" && p.retry) return T.setup.retrying(p.retry.attempt, p.retry.attempts, p.retry.wait_s);
  if (p.state === "done") return "";
  const percent = p.total ? Math.min(100, Math.floor((p.done / p.total) * 100)) : 0;
  return T.setup.progress(formatBytes(p.done), formatBytes(p.total), percent);
}

/**
 * Блок выбора модели. `onChoose(name)` сохраняет выбор в настройках.
 * Возвращает { el, update }: update перерисовывает блок по состоянию скачивания.
 */
export function createWhisperModels({ onChoose }) {
  const el = h("div.models", { role: "radiogroup", "aria-label": T.settings.whisper.label });
  /** Отмеченные для скачивания. Выбранная, но не скачанная модель отмечается сама. */
  const marked = new Set();

  function components() {
    const list = get().setup?.components ?? [];
    return new Map(list.filter((c) => c.id.startsWith("whisper:")).map((c) => [c.id, c]));
  }

  function render() {
    const t = T.settings.whisper;
    const chosen = get().settings?.whisper_model;
    const comps = components();
    const installing = Boolean(get().setup?.installing);
    const progress = get().setupProgress ?? {};
    // Пока статус не пришёл, не показываем ни «скачана», ни размер, только выбор.
    const known = comps.size > 0;
    const focused = el.contains(document.activeElement) ? document.activeElement.dataset.focusKey : null;

    const rows = NAMES.map((name) => {
      const id = idOf(name);
      const c = comps.get(id);
      const p = progress[id];
      const active = installing && p && ["start", "progress", "retry"].includes(p.state);
      const selected = name === chosen;
      const [title, hint] = t.options[name];
      if (c && c.installed) marked.delete(id);
      if (selected && c && !c.installed && !installing && !p) marked.add(id);

      const status = !known
        ? null
        : c?.installed
          ? h("span.chip.chip--green", null, icon("check", 16), t.installed)
          : h("label.model__mark", { title: t.markHint },
              h("input.check", {
                type: "checkbox",
                checked: marked.has(id) || active,
                disabled: installing,
                "aria-label": t.mark(title),
                "data-focus-key": `mark-${name}`,
                onchange: (e) => {
                  if (e.target.checked) marked.add(id);
                  else marked.delete(id);
                  render();
                },
              }),
              h("span.t-subtitle.muted", null, formatBytes(c?.size ?? 0)),
            );

      const line = progressText(p);
      return h("div.model" + (selected ? ".model--selected" : "") + (active ? ".model--active" : ""), null,
        h("button.model__pick", {
          type: "button",
          role: "radio",
          "aria-checked": String(selected),
          "data-focus-key": `pick-${name}`,
          onclick: () => {
            if (selected) return;
            if (c && !c.installed) marked.add(id);
            onChoose(name);
          },
        },
          h("span.model__radio", { "aria-hidden": "true" }),
          h("span.model__text", null,
            h("span.model__title", null, title, selected && h("span.chip.chip--blue", null, t.inUse)),
            h("span.t-subtitle.muted", null, hint),
          ),
        ),
        status,
        active ? h("div.progress.model__progress", null,
          h("div.progress__bar", { style: p.total ? `width: ${Math.min(100, (p.done / p.total) * 100)}%` : "" })) : null,
        line ? h("div.t-subtitle.model__line" + (p?.state === "error" ? ".model__line--error" : ""), { role: "status" }, line) : null,
      );
    });

    const chosenComp = comps.get(idOf(chosen));
    const missing = known && chosenComp && !chosenComp.installed;
    const picked = [...marked].filter((id) => comps.get(id) && !comps.get(id).installed);
    const bytes = picked.reduce((n, id) => n + (comps.get(id)?.size ?? 0), 0);

    const footer = [];
    if (missing && !installing) footer.push(h("p.models__warn.t-subtitle", null, icon("exclamation", 16), t.chosenMissing));
    if (installing) {
      footer.push(h("button.btn", { type: "button", onclick: actions.setupCancel }, T.setup.stop));
    } else if (picked.length) {
      footer.push(h("button.btn.btn--primary", { type: "button", "data-focus-key": "download", onclick: () => actions.setupInstall(picked) },
        icon("download", 18), t.download(picked.length, formatBytes(bytes))));
    }

    clear(el).append(...rows, footer.length ? h("div.models__footer", null, footer) : null);
    if (focused) el.querySelector(`[data-focus-key="${focused}"]`)?.focus();
  }

  render();
  if (!get().setup) actions.setupRefresh();
  return { el, update: render };
}
