// Мелкие помощники для сборки DOM и форматирования.

import { T } from "./strings.js";
import { icon } from "./icons.js";

/** h("div.card", { onclick }, "текст", child) — элемент с классами, свойствами и детьми. */
export function h(tag, props, ...children) {
  const [name, ...classes] = tag.split(".");
  const el = document.createElement(name || "div");
  if (classes.length) el.className = classes.join(" ");
  if (props) {
    for (const [key, value] of Object.entries(props)) {
      if (value == null || value === false) continue;
      if (key.startsWith("on")) el.addEventListener(key.slice(2).toLowerCase(), value);
      else if (key in el && key !== "list") el[key] = value;
      else el.setAttribute(key, value === true ? "" : value);
    }
  }
  for (const child of children.flat()) {
    if (child == null || child === false) continue;
    el.append(child instanceof Node ? child : document.createTextNode(String(child)));
  }
  return el;
}

export function clear(el) {
  el.replaceChildren();
  return el;
}

/** «м:сс» или «ч:мм:сс». */
export function formatTime(ms) {
  const sec = Math.max(0, Math.floor(ms / 1000));
  const hours = Math.floor(sec / 3600);
  const min = Math.floor((sec % 3600) / 60);
  const pad = (n) => String(n).padStart(2, "0");
  return hours > 0 ? `${hours}:${pad(min)}:${pad(sec % 60)}` : `${min}:${pad(sec % 60)}`;
}

export function formatDuration(sec) {
  if (sec == null) return "";
  const total = Math.round(sec);
  const hours = Math.floor(total / 3600);
  const min = Math.floor((total % 3600) / 60);
  if (hours > 0) return `${hours} ч ${min} мин`;
  if (min > 0) return `${min} мин`;
  return `${total} с`;
}

const dayFormat = new Intl.DateTimeFormat("ru-RU", { day: "numeric", month: "long" });
const timeFormat = new Intl.DateTimeFormat("ru-RU", { hour: "2-digit", minute: "2-digit" });

export function formatDate(unixSec) {
  const d = new Date(unixSec * 1000);
  const today = new Date();
  const yesterday = new Date(today.getTime() - 86400000);
  if (d.toDateString() === today.toDateString()) return `сегодня, ${timeFormat.format(d)}`;
  if (d.toDateString() === yesterday.toDateString()) return `вчера, ${timeFormat.format(d)}`;
  return dayFormat.format(d);
}

export const STATUS_TEXT = T.status;
export const STAGE_TEXT = T.stage;
export const DEVICE_TEXT = T.device;

const SPEAKER_COLORS = ["blue", "green", "pink", "brown", "teal", "indigo", "red", "cyan", "yellow"];

export const speakerColor = (n) => SPEAKER_COLORS[n % SPEAKER_COLORS.length];
/** Имя говорящего: заданное пользователем или «Говорящий N». `names[i]` — имя говорящего `i`. */
export const speakerName = (n, names = []) => names[n]?.trim() || `Говорящий ${n + 1}`;

/** «487 МБ», «6,7 ГБ». */
export function formatBytes(bytes) {
  if (!bytes) return "0 МБ";
  const mb = bytes / 1_000_000;
  if (mb < 1000) return `${Math.max(1, Math.round(mb))} МБ`;
  return `${(mb / 1000).toFixed(1).replace(".", ",")} ГБ`;
}

/**
 * Пустое состояние, ошибка или прерывание: значок, заголовок, пояснение, действия.
 * `tone`: "error" красит значок красным; `plain` убирает карточку (для боковой колонки).
 */
export function emptyState({ iconName, title, text, actions = [], tone = "", plain = false, size = 24 }) {
  return h(
    "div.empty" + (tone === "error" ? ".empty--error" : "") + (plain ? ".empty--plain" : ""),
    null,
    iconName && h("span.empty__icon", null, icon(iconName, size)),
    title && h("h2.t-title-20", null, title),
    text && h("p", null, text),
    actions.length ? h("div.empty__actions", null, actions) : null,
  );
}

/**
 * Подтверждение в стиле приложения. Возвращает Promise<boolean>.
 * Фокус сначала на «Отмене»; Esc и клик по затемнению отменяют.
 */
export function confirmDialog({ title, text, confirm, cancel, danger = false }) {
  return new Promise((resolve) => {
    const previous = document.activeElement;
    const cancelBtn = h("button.btn", { type: "button" }, cancel);
    const okBtn = h("button.btn" + (danger ? ".btn--danger" : ".btn--primary"), { type: "button" }, confirm);
    const box = h(
      "div.modal__box",
      { role: "alertdialog", "aria-modal": "true", "aria-labelledby": "modal-title", "aria-describedby": "modal-text" },
      h("h2.t-title-20", { id: "modal-title" }, title),
      h("p.muted", { id: "modal-text" }, text),
      h("div.modal__actions", null, cancelBtn, okBtn),
    );
    const overlay = h("div.modal", null, box);

    const finish = (result) => {
      overlay.remove();
      document.removeEventListener("keydown", onKey, true);
      previous?.focus?.();
      resolve(result);
    };
    function onKey(e) {
      if (e.key === "Escape") {
        e.preventDefault();
        finish(false);
      } else if (e.key === "Tab") {
        e.preventDefault();
        (document.activeElement === cancelBtn ? okBtn : cancelBtn).focus();
      }
    }
    cancelBtn.addEventListener("click", () => finish(false));
    okBtn.addEventListener("click", () => finish(true));
    overlay.addEventListener("pointerdown", (e) => {
      if (e.target === overlay) finish(false);
    });
    document.addEventListener("keydown", onKey, true);
    document.body.append(overlay);
    cancelBtn.focus();
  });
}

/** Имя файла из пути с любыми разделителями. */
export const fileName = (path) => String(path).split(/[\\/]/).pop();

/** Строка раздела настроек: название с пояснением слева, элемент управления справа. */
export function row(title, hint, control) {
  return h("div.row", null,
    h("div.row__text", null, h("div.strong", null, title), hint && h("div.t-subtitle.muted", null, hint)),
    h("div.row__control", null, control),
  );
}
