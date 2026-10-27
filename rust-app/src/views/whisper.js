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

const RING_LEN = 2 * Math.PI * 9;

/** Кольцо хода скачивания без текста. При наведении превращается в крестик отмены. */
function makeRing(p, label) {
  const btn = h("button.btn.btn--icon.model__ring", { type: "button", "aria-label": label, title: label, onclick: actions.setupCancel });
  btn.innerHTML = `<svg class="model__ring-svg" viewBox="0 0 24 24" width="24" height="24" aria-hidden="true">
    <circle class="model__ring-track" cx="12" cy="12" r="9"/><circle class="model__ring-fill" cx="12" cy="12" r="9"/></svg>`;
  btn.append(icon("x", 16));
  setRing(btn, p);
  return btn;
}

function setRing(btn, p) {
  const fill = btn.querySelector(".model__ring-fill");
  const share = p?.total ? Math.min(1, p.done / p.total) : 0.25;
  fill.style.strokeDasharray = `${RING_LEN * share} ${RING_LEN}`;
  btn.classList.toggle("model__ring--wait", !p?.total);
}

/**
 * Блок выбора модели. `onChoose(name)` сохраняет выбор в настройках.
 * Возвращает { el, update }: update перерисовывает блок по состоянию скачивания.
 */
export function createWhisperModels({ onChoose }) {
  const el = h("div.models", { role: "radiogroup", "aria-label": T.settings.whisper.label });
  /** Кнопка «Скачать всё»: лежит вне списка, в шапке блока настроек (справа вверху). */
  const action = h("div.models__action");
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

    // Ход скачивания приходит много раз в секунду. Если состав блока не изменился, обновляем
    // только полосы и подписи: пересозданная кнопка теряла бы щелчок и фокус.
    const signature = JSON.stringify([
      chosen,
      installing,
      [...comps.values()].map((c) => [c.id, c.installed, c.size]),
      NAMES.map((name) => progress[idOf(name)]?.state ?? null),
    ]);
    if (signature === lastSignature) {
      for (const [id, { ring, line }] of live) {
        const p = progress[id];
        if (ring) setRing(ring, p);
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
          : active
            ? makeRing(p, t.cancel(title))
            : h("button.btn.btn--icon.model__dl", {
                type: "button",
                disabled: installing,
                "aria-label": t.mark(title),
                title: `${t.mark(title)} · ${formatBytes(c?.size ?? 0)}`,
                "data-focus-key": `dl-${name}`,
                onclick: () => actions.setupInstall([id]),
              }, icon("download", 20));

      const text = progressText(p);
      const ring = active ? status : null;
      const line = c && !c.installed
        ? h("div.t-subtitle.model__line" + (p?.state === "error" ? ".model__line--error" : ""), { role: "status", hidden: !text }, text)
        : null;
      live.set(id, { ring, line });
      return h("div.model" + (selected ? ".model--selected" : "") + (active ? ".model--active" : ""), null,
        h("button.model__pick", {
          type: "button",
          role: "radio",
          "aria-checked": String(selected),
          "data-focus-key": `pick-${name}`,
          onclick: () => {
            if (selected) return;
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
        line,
      );
    });

    const chosenComp = comps.get(idOf(chosen));
    const missing = known && chosenComp && !chosenComp.installed;
    const absent = NAMES.map(idOf).filter((id) => comps.get(id) && !comps.get(id).installed);
    const bytes = absent.reduce((n, id) => n + (comps.get(id)?.size ?? 0), 0);

    const footer = [];
    if (missing && !installing) footer.push(h("p.models__warn.t-subtitle", null, icon("exclamation", 16), t.chosenMissing));
    clear(action);
    if (!installing && absent.length) {
      action.append(h("button.btn", { type: "button", title: t.downloadAllHint(formatBytes(bytes)), onclick: () => actions.setupInstall(absent) },
        icon("download", 18), t.downloadAll));
    }

    clear(el).append(...rows, ...(footer.length ? [h("div.models__footer", null, footer)] : []));
    if (focused) el.querySelector(`[data-focus-key="${focused}"]`)?.focus();
  }

  render();
  if (!get().setup) actions.setupRefresh();
  return { el, action, update: render };
}
