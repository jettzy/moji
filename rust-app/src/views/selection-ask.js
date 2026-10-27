// Кнопка «Спросить об этом» рядом с выделенным текстом расшифровки.

import { h } from "../ui.js";
import { icon } from "../icons.js";
import { T } from "../strings.js";
import { buildQuote } from "../quote.js";

/**
 * `container` — список реплик, `textEls()` — элементы с текстом реплик (без времени и меток говорящих;
 * функция, потому что реплики пересобираются после правки говорящих),
 * `onAsk(quote)` — что сделать с цитатой. Возвращает `{ el, destroy }`: `el` кладётся на страницу один раз.
 */
export function createSelectionAsk({ container, textEls, onAsk }) {
  const button = h("button.btn.btn--primary.btn--small.ask-selection", { type: "button", hidden: true, onclick: ask }, icon("chat-bubbles", 16), T.ask.aboutThis);
  // Нажатие на кнопку не должно сбрасывать выделение раньше, чем мы возьмём из него текст.
  button.addEventListener("mousedown", (e) => e.preventDefault());
  let quote = "";
  let pointerDown = false;
  let frame = 0;

  /** Выделенный кусок одной реплики: выделение может начинаться и заканчиваться посреди её текста. */
  function partOf(range, el) {
    if (!range.intersectsNode(el)) return "";
    const full = document.createRange();
    full.selectNodeContents(el);
    const part = range.cloneRange();
    if (part.compareBoundaryPoints(Range.START_TO_START, full) < 0) part.setStart(full.startContainer, full.startOffset);
    if (part.compareBoundaryPoints(Range.END_TO_END, full) > 0) part.setEnd(full.endContainer, full.endOffset);
    return part.toString();
  }

  function hide() {
    button.hidden = true;
    quote = "";
  }

  function update() {
    frame = 0;
    const sel = window.getSelection();
    if (pointerDown || !sel || sel.rangeCount === 0 || sel.isCollapsed) return hide();
    const range = sel.getRangeAt(0);
    // Только выделение целиком внутри расшифровки: из шапки, вопросов или поиска вопрос не задаём.
    if (!container.contains(range.startContainer) || !container.contains(range.endContainer)) return hide();
    const text = buildQuote(textEls().map((el) => partOf(range, el)));
    if (!text) return hide();
    const rect = range.getBoundingClientRect();
    if (rect.bottom < 0 || rect.top > window.innerHeight) return hide();
    quote = text;
    button.hidden = false;
    const width = button.offsetWidth;
    const height = button.offsetHeight;
    const gap = 8;
    // Над выделением; если там тесно (прилипшие плеер и шапка текста), то под ним, но не под панелью вопросов.
    const head = document.querySelector(".text-head");
    const panel = document.querySelector(".ask-popup--open");
    const minTop = Math.max(8, head ? head.getBoundingClientRect().bottom + 4 : 0);
    const maxBottom = panel ? panel.getBoundingClientRect().top - 4 : window.innerHeight - 8;
    let top = rect.top - height - gap;
    if (top < minTop) {
      const below = rect.bottom + gap;
      top = below + height <= maxBottom ? below : Math.max(top, 8);
    }
    top = Math.min(top, window.innerHeight - height - 8);
    const left = Math.min(Math.max(rect.left + rect.width / 2 - width / 2, 8), window.innerWidth - width - 8);
    button.style.top = `${Math.round(top)}px`;
    button.style.left = `${Math.round(left)}px`;
  }

  const schedule = () => {
    if (!frame) frame = requestAnimationFrame(update);
  };
  const onPointerDown = (e) => {
    if (button.contains(e.target)) return;
    pointerDown = true;
    hide();
  };
  const onPointerUp = () => {
    if (!pointerDown) return;
    pointerDown = false;
    schedule();
  };

  function ask() {
    const text = quote;
    window.getSelection()?.removeAllRanges();
    hide();
    if (text) onAsk(text);
  }

  document.addEventListener("selectionchange", schedule);
  document.addEventListener("pointerdown", onPointerDown);
  document.addEventListener("pointerup", onPointerUp);
  // Страница или список прокручиваются: кнопка идёт за выделением.
  window.addEventListener("scroll", schedule, true);
  window.addEventListener("resize", schedule);

  return {
    el: button,
    destroy() {
      cancelAnimationFrame(frame);
      document.removeEventListener("selectionchange", schedule);
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("scroll", schedule, true);
      window.removeEventListener("resize", schedule);
    },
  };
}
