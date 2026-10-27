// Свои элементы управления вместо системных: выпадающий список, меню на кнопке, ползунок.
// Оформлены по токенам primitives/, работают с клавиатуры.

import { h } from "./ui.js";
import { icon } from "./icons.js";

let openMenu = null;

/** Закрывает открытое меню (если есть). */
export function closeMenu() {
  openMenu?.close();
}

/**
 * Общее ядро меню. Меню рисуется поверх страницы (position: fixed), чтобы его не обрезали
 * карточки с overflow. `items`: [{ key, label, hint }]. Возвращает { open, close, isOpen }.
 */
function createMenu({ anchor, items: source, getSelected = () => null, label, title = null, onChoose, onClose, trigger = "click" }) {
  /** Пункты можно задать функцией: тогда они строятся заново при каждом открытии. */
  let items = typeof source === "function" ? [] : source;
  let selected = null;
  let menu = null;
  let active = -1;
  let watcher = null;

  const paintActive = () => {
    [...menu.querySelectorAll(".menu__item")].forEach((el, i) => {
      el.classList.toggle("menu__item--active", i === active);
      if (i === active) el.scrollIntoView({ block: "nearest" });
    });
  };

  function place() {
    const r = anchor.getBoundingClientRect();
    const gap = 6;
    menu.style.minWidth = `${r.width}px`;
    menu.style.left = `${Math.min(r.left, Math.max(8, innerWidth - menu.offsetWidth - 8))}px`;
    const below = innerHeight - r.bottom - gap - 8;
    const above = r.top - gap - 8;
    const flip = menu.scrollHeight > below && above > below;
    menu.style.maxHeight = `${Math.max(120, Math.min(flip ? above : below, 320))}px`;
    menu.style.top = flip ? "" : `${r.bottom + gap}px`;
    menu.style.bottom = flip ? `${innerHeight - r.top + gap}px` : "";
  }

  const choose = (key) => {
    close();
    anchor.focus();
    onChoose(key);
  };

  function onDocPointer(e) {
    if (!menu.contains(e.target) && !anchor.contains(e.target)) close();
  }

  function onKey(e) {
    const last = items.length - 1;
    const move = (to) => {
      e.preventDefault();
      active = to;
      paintActive();
    };
    if (e.key === "Escape") {
      e.preventDefault();
      close();
      anchor.focus();
    } else if (e.key === "ArrowDown") move(Math.min(active + 1, last));
    else if (e.key === "ArrowUp") move(Math.max(active - 1, 0));
    else if (e.key === "Home") move(0);
    else if (e.key === "End") move(last);
    else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      if (active >= 0) choose(items[active].key);
    } else if (e.key === "Tab") close();
  }

  // Прокрутка страницы не закрывает меню: во время воспроизведения текст прокручивается сам
  // к текущей фразе, и меню закрывалось бы, едва открывшись. Меню едет за своей кнопкой
  // и закрывается, только когда кнопка ушла из вида.
  const onScroll = (e) => {
    if (!menu || menu.contains(e.target)) return;
    const r = anchor.getBoundingClientRect();
    if (!anchor.isConnected || r.bottom < 0 || r.top > innerHeight || r.width === 0) close();
    else place();
  };

  function open() {
    if (menu) return;
    closeMenu();
    if (typeof source === "function") items = source();
    selected = getSelected();
    active = Math.max(0, items.findIndex((it) => it.key === selected));
    menu = h(
      "div.menu",
      { role: "menu", "aria-label": label },
      title && h("div.menu__title.t-caption.muted", { "aria-hidden": "true" }, title),
      items.map((it, i) =>
        h(
          "div.menu__item",
          {
            role: selected === null ? "menuitem" : "option",
            "aria-selected": selected === null ? null : String(it.key === selected),
            onpointerdown: (e) => e.preventDefault(),
            onclick: () => choose(it.key),
            onpointermove: () => {
              if (active !== i) {
                active = i;
                paintActive();
              }
            },
          },
          h("span.menu__text", null, h("span", null, it.label), it.hint && h("span.t-subtitle.muted", null, it.hint)),
          it.key === selected && h("span.menu__check", null, icon("check", 18)),
        ),
      ),
    );
    if (selected !== null) menu.setAttribute("role", "listbox");
    document.body.append(menu);
    place();
    paintActive();
    anchor.setAttribute("aria-expanded", "true");
    document.addEventListener("pointerdown", onDocPointer, true);
    document.addEventListener("keydown", onKey, true);
    addEventListener("resize", close);
    addEventListener("scroll", onScroll, true);
    openMenu = { close };
    // Если кнопку убрали со страницы (экран перерисовался), меню закрывается вместе с ней.
    watcher = new MutationObserver(() => {
      if (!anchor.isConnected) close();
    });
    watcher.observe(document.body, { childList: true, subtree: true });
  }

  function close() {
    if (!menu) return;
    menu.remove();
    menu = null;
    watcher?.disconnect();
    anchor.setAttribute("aria-expanded", "false");
    document.removeEventListener("pointerdown", onDocPointer, true);
    document.removeEventListener("keydown", onKey, true);
    removeEventListener("resize", close);
    removeEventListener("scroll", onScroll, true);
    if (openMenu?.close === close) openMenu = null;
    onClose?.();
  }

  if (trigger === "context") {
    // Меню по правой кнопке или клавише контекстного меню; обычный щелчок остаётся за элементом.
    anchor.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      open();
    });
    // С клавиатуры: Shift+F10 и клавиша меню (не везде они сами вызывают contextmenu).
    anchor.addEventListener("keydown", (e) => {
      if ((e.key === "F10" && e.shiftKey) || e.key === "ContextMenu") {
        e.preventDefault();
        open();
      }
    });
  } else {
    anchor.addEventListener("click", () => (menu ? close() : open()));
    anchor.addEventListener("keydown", (e) => {
      if (!menu && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
        e.preventDefault();
        open();
      }
    });
  }

  return { open, close, isOpen: () => Boolean(menu) };
}

/** Выпадающий список. `options`: [[значение, подпись, пояснение]]; в кнопке видна только подпись. */
export function dropdown({ options, value, onChange, label, disabled = false, className = "" }) {
  let current = value;
  const text = h("span.dropdown__text");
  const button = h(
    "button.dropdown" + (className ? `.${className}` : ""),
    { type: "button", disabled, "aria-haspopup": "listbox", "aria-expanded": "false", "aria-label": label },
    text,
    h("span.dropdown__chevron", null, icon("chevron-down", 18)),
  );
  const show = () => {
    text.textContent = options.find(([key]) => key === current)?.[1] ?? "";
  };
  show();

  createMenu({
    anchor: button,
    items: options.map(([key, name, hint]) => ({ key, label: name, hint })),
    getSelected: () => current,
    label,
    onChoose: (key) => {
      if (key === current) return;
      current = key;
      show();
      onChange?.(key);
    },
  });
  return button;
}

/**
 * Кнопка с меню действий. `items`: [{ key, label, hint }] или функция, которая их строит; `onSelect(key)`.
 * Возвращает кнопку; подпись и иконку задаёт вызывающий.
 */
export function menuButton({ button, items, label, onSelect }) {
  button.setAttribute("aria-haspopup", "menu");
  button.setAttribute("aria-expanded", "false");
  createMenu({ anchor: button, items, label, onChoose: onSelect });
  return button;
}

/**
 * Контекстное меню элемента: открывается правой кнопкой или клавишей меню, щелчок остаётся
 * за элементом. `items` — массив или функция, которая строит пункты при открытии.
 */
export function contextMenu({ anchor, items, label, title = null, onSelect }) {
  createMenu({ anchor, items, label, title, onChoose: onSelect, trigger: "context" });
  return anchor;
}

/** Ползунок по токенам: дорожка, заливка, бегунок. `format` показывает значение рядом. */
export function slider({ min, max, step, value, label, format = String, onInput, onChange }) {
  let current = value;
  const fill = h("div.range__fill");
  const thumb = h("div.range__thumb");
  const out = h("span.range-value.t-subtitle");
  const track = h(
    "div.range.range--setting",
    { role: "slider", tabIndex: 0, "aria-label": label, "aria-valuemin": min, "aria-valuemax": max },
    h("div.range__track", null, fill),
    thumb,
  );

  const snap = (v) => {
    const n = Math.round((v - min) / step) * step + min;
    return Math.min(max, Math.max(min, Number(n.toFixed(6))));
  };

  function paint() {
    const ratio = (current - min) / (max - min);
    fill.style.width = `${ratio * 100}%`;
    thumb.style.left = `${ratio * 100}%`;
    out.textContent = format(current);
    track.setAttribute("aria-valuenow", current);
    track.setAttribute("aria-valuetext", format(current));
  }

  function setValue(v, commit) {
    const next = snap(v);
    const changed = next !== current;
    current = next;
    paint();
    if (changed) onInput?.(current);
    if (commit && changed) onChange?.(current);
  }

  track.addEventListener("pointerdown", (e) => {
    const rect = track.getBoundingClientRect();
    const at = (ev) => min + Math.min(1, Math.max(0, (ev.clientX - rect.left) / rect.width)) * (max - min);
    const before = current;
    setValue(at(e), false);
    track.setPointerCapture(e.pointerId);
    const move = (ev) => setValue(at(ev), false);
    track.addEventListener("pointermove", move);
    track.addEventListener(
      "pointerup",
      () => {
        track.removeEventListener("pointermove", move);
        if (current !== before) onChange?.(current);
      },
      { once: true },
    );
  });
  track.addEventListener("keydown", (e) => {
    const delta = { ArrowLeft: -step, ArrowDown: -step, ArrowRight: step, ArrowUp: step }[e.key];
    if (delta) {
      e.preventDefault();
      setValue(current + delta, true);
    } else if (e.key === "Home") {
      e.preventDefault();
      setValue(min, true);
    } else if (e.key === "End") {
      e.preventDefault();
      setValue(max, true);
    }
  });

  paint();
  return h("div.slider", null, track, out);
}
