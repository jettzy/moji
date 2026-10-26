// Мелкие помощники для сборки DOM и форматирования.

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
  if (hours > 0) return `${hours} ч ${min} мин`;
  if (min > 0) return `${min} мин`;
  return `${total} с`;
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

export const STATUS_TEXT = {
  queued: "В очереди",
  processing: "Обрабатывается",
  done: "Готово",
  error: "Ошибка",
  interrupted: "Прервано",
};

export const STAGE_TEXT = {
  decoding: "Читаю звук",
  transcribing: "Расшифровываю",
  diarizing: "Определяю говорящих",
  saving: "Сохраняю",
};

export const DEVICE_TEXT = { gpu: "Видеокарта", cpu: "Процессор" };

const SPEAKER_COLORS = ["blue", "green", "pink", "brown", "teal", "indigo", "red", "cyan", "yellow"];

export const speakerColor = (n) => SPEAKER_COLORS[n % SPEAKER_COLORS.length];
export const speakerName = (n) => `Говорящий ${n + 1}`;

/** «487 МБ», «6,7 ГБ». */
export function formatBytes(bytes) {
  if (!bytes) return "0 МБ";
  const mb = bytes / 1_000_000;
  if (mb < 1000) return `${Math.max(1, Math.round(mb))} МБ`;
  return `${(mb / 1000).toFixed(1).replace(".", ",")} ГБ`;
}
