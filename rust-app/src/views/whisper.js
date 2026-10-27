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
  let lastSignature = "";
  /** Полоса и подпись хода каждой модели: их обновляем на месте. */
  const live = new Map();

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
    for (const name of NAMES) {
      const id = idOf(name);
      const c = comps.get(id);
      if (c && c.installed) marked.delete(id);
      if (name === chosen && c && !c.installed && !installing && !progress[id]) marked.add(id);
    }

    // Ход скачивания приходит много раз в секунду. Если состав блока не изменился, обновляем
    // только полосы и подписи: пересозданная кнопка теряла бы щелчок и фокус.
    const signature = JSON.stringify([
      chosen,
      installing,
      [...comps.values()].map((c) => [c.id, c.installed, c.size]),
      [...marked].sort(),
      NAMES.map((name) => progress[idOf(name)]?.state ?? null),
    ]);
    if (signature === lastSignature) {
      for (const [id, { fill, line }] of live) {
        const p = progress[id];
        if (fill && p?.total) fill.style.width = `${Math.min(100, (p.done / p.total) * 100)}%`;
        if (line) {
          line.textContent = progressText(p);
          line.hidden = !line.textContent;
        }
      }
      return;
    }
    lastSignature = signature;
    live.clear();
    const focused = el.contains(document.activeElement) ? document.activeElement.dataset.focusKey : null;

    const rows = NAMES.map((name) => {
      const id = idOf(name);
      const c = comps.get(id);
      const p = progress[id];
      const active = installing && p && ["start", "progress", "retry"].includes(p.state);
      const selected = name === chosen;
      const [title, hint] = t.options[name];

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

      const text = progressText(p);
      const fill = active ? h("div.progress__bar", { style: p.total ? `width: ${Math.min(100, (p.done / p.total) * 100)}%` : "" }) : null;
      const line = c && !c.installed
        ? h("div.t-subtitle.model__line" + (p?.state === "error" ? ".model__line--error" : ""), { role: "status", hidden: !text }, text)
        : null;
      live.set(id, { fill, line });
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
        fill ? h("div.progress.model__progress", null, fill) : null,
        line,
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
