/** Выполняется в странице: подсказки полей, которые не помещаются, и обрезанный текст без многоточия или подсказки. */
export function findTextProblems() {
  const out = [];
  const ctx = document.createElement("canvas").getContext("2d");
  for (const input of document.querySelectorAll("input")) {
    if (!input.placeholder || !input.offsetParent) continue;
    const cs = getComputedStyle(input);
    ctx.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
    // У input clientWidth в Chromium может уже исключать padding: не вычитаем его дважды.
    const have = input.offsetWidth - parseFloat(cs.borderLeftWidth) - parseFloat(cs.borderRightWidth)
      - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    if (ctx.measureText(input.placeholder).width > have) out.push(`подсказка поля не помещается: «${input.placeholder}»`);
  }
  for (const el of document.querySelectorAll("body *")) {
    if (!el.offsetParent || el.closest("svg") || !el.textContent.trim()) continue;
    const cs = getComputedStyle(el);
    const clipped = (cs.overflowX === "hidden" || cs.overflowX === "auto") && el.scrollWidth > el.clientWidth + 1;
    if (clipped && (cs.textOverflow !== "ellipsis" || !(el.title || el.parentElement?.title))) {
      out.push(`текст обрезан без многоточия или подсказки: «${el.textContent.trim().slice(0, 40)}»`);
    }
  }
  return out;
}

