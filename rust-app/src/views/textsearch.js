// Поиск по тексту расшифровки: подсветка совпадений, счётчик, переходы вперёд и назад.
// Ищет без учёта регистра, «ё» считается за «е».

import { h } from "../ui.js";
import { icon } from "../icons.js";
import { T } from "../strings.js";

const normalize = (text) => text.toLowerCase().replaceAll("ё", "е");

/**
 * `items`: [{ el, text }] — элемент с текстом предложения и сам текст.
 * `onJump(mark)` вызывается, когда нужно показать текущее совпадение.
 */
export function createTextSearch({ items = [], onJump }) {
  let matches = [];
  let current = -1;

  const input = h("input.field.tsearch__input", {
    type: "search",
    placeholder: T.record.searchPlaceholder,
    "aria-label": T.record.searchLabel,
    autocomplete: "off",
    oninput: () => run(),
    onkeydown: (e) => {
      if (e.key === "Enter") {
        e.preventDefault();
        step(e.shiftKey ? -1 : 1);
      } else if (e.key === "Escape") {
        e.preventDefault();
        input.value = "";
        run();
        input.blur();
      }
    },
  });
  const count = h("span.tsearch__count.t-subtitle.muted", { role: "status" });
  const prev = h("button.btn.btn--icon.btn--tiny", { type: "button", "aria-label": T.record.searchPrev, title: T.record.searchPrev, onclick: () => step(-1) }, icon("chevron-up", 16));
  const next = h("button.btn.btn--icon.btn--tiny", { type: "button", "aria-label": T.record.searchNext, title: T.record.searchNext, onclick: () => step(1) }, icon("chevron-down", 16));
  const nav = h("span.tsearch__nav", null, prev, next);
  const clearBtn = h("button.btn.btn--icon.btn--tiny.tsearch__clear", {
    type: "button",
    hidden: true,
    "aria-label": T.record.searchClear,
    title: T.record.searchClear,
    onclick: () => {
      input.value = "";
      run();
      input.focus();
    },
  }, icon("x", 16));
  // Значок, счётчик и крестик лежат внутри рамки поля, стрелки правее: ширина поля не меняется при вводе.
  const el = h("div.tsearch", null,
    h("div.tsearch__box", null,
      h("span.tsearch__icon", null, icon("magnifying-glass", 18)),
      input,
      count,
      clearBtn,
    ),
    nav,
  );

  /** Возвращает исходный текст, если в предложении была подсветка. */
  function reset() {
    for (const item of items) {
      if (item.marked) {
        item.el.textContent = item.text;
        item.marked = false;
      }
    }
    matches = [];
    current = -1;
  }

  /** `keep`: текст перерисовали, а запрос тот же — остаёмся на том же совпадении и не прокручиваем. */
  function run({ keep = false } = {}) {
    const was = current;
    reset();
    const query = normalize(input.value.trim());
    if (query) {
      for (const item of items) {
        const hay = normalize(item.text);
        let from = 0;
        const parts = [];
        for (let at = hay.indexOf(query); at !== -1; at = hay.indexOf(query, from)) {
          if (at > from) parts.push(item.text.slice(from, at));
          const mark = h("mark", null, item.text.slice(at, at + query.length));
          parts.push(mark);
          matches.push(mark);
          from = at + query.length;
        }
        if (parts.length) {
          if (from < item.text.length) parts.push(item.text.slice(from));
          item.el.replaceChildren(...parts);
          item.marked = true;
        }
      }
      if (matches.length) show(keep ? Math.min(Math.max(was, 0), matches.length - 1) : 0, !keep);
    }
    paintCount(Boolean(query));
  }

  function show(index, jump = true) {
    matches[current]?.classList.remove("mark--current");
    current = (index + matches.length) % matches.length;
    matches[current].classList.add("mark--current");
    if (jump) onJump?.(matches[current]);
    paintCount(true);
  }

  function step(delta) {
    if (matches.length) show(current + delta);
  }

  function paintCount(hasQuery) {
    prev.disabled = next.disabled = matches.length < 2;
    clearBtn.hidden = !input.value;
    count.textContent = !hasQuery ? "" : matches.length ? T.record.searchCount(current + 1, matches.length) : T.record.searchNone;
  }

  return {
    el,
    focus() {
      input.focus();
      input.select();
    },
    /** Новые элементы текста (расшифровку перерисовали): запрос и подсветка сохраняются. */
    setItems(next) {
      reset();
      items = next;
      run({ keep: true });
    },
    destroy: reset,
  };
}
