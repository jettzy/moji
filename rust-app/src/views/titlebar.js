// Своя шапка окна вместо системной рамки (PLAN O4.7), как в Telegram Desktop: название слева,
// «Свернуть», «Развернуть» и «Закрыть» справа, цвет следует теме. За шапку окно перетаскивается,
// двойной щелчок разворачивает его: это делает Tauri по атрибуту data-tauri-drag-region
// (атрибут действует только на свой элемент, поэтому он и на шапке, и на названии).

import { h } from "../ui.js";
import { icon } from "../icons.js";
import { T } from "../strings.js";
import { windowControls } from "../api.js";

function control(name, label, onclick, extra = "") {
  return h(`button.titlebar__btn${extra}`, { type: "button", "aria-label": label, title: label, onclick }, icon(name, 16));
}

export function createTitlebar() {
  const maxBtn = control("square", T.window.maximize, () => windowControls.toggleMaximize());

  /** Развёрнутое окно: вместо квадрата два квадрата и подпись «Восстановить». */
  async function sync() {
    const max = await windowControls.isMaximized();
    const label = max ? T.window.restore : T.window.maximize;
    maxBtn.replaceChildren(icon(max ? "copy" : "square", 16));
    maxBtn.setAttribute("aria-label", label);
    maxBtn.title = label;
  }
  sync().catch(() => {});
  windowControls.onResized(() => sync().catch(() => {})).catch(() => {});

  return h("header.titlebar", { "data-tauri-drag-region": true },
    h("span.titlebar__title.t-subtitle", { "data-tauri-drag-region": true }, T.app),
    h("div.titlebar__controls", null,
      control("minus", T.window.minimize, () => windowControls.minimize()),
      maxBtn,
      control("x", T.window.close, () => windowControls.close(), ".titlebar__btn--close"),
    ),
  );
}
