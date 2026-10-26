// Мелкие помощники для сборки DOM и форматирования.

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

export * from "./format.js";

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
