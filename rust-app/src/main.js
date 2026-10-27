import "../../primitives/colors.css";
import "./typography.css";
import "../../primitives/layout.css";
import "../../primitives/icons.css";
import "./style.css";

import { h, clear } from "./ui.js";
import { T } from "./strings.js";
import { initTheme } from "./theme.js";
import { icon } from "./icons.js";
import { api, listen, listenDrop } from "./api.js";
import { get, set, subscribe } from "./state.js";
import { actions } from "./actions.js";
import { renderSidebar } from "./views/sidebar.js";
import { mountHome } from "./views/home.js";
import { mountRecord } from "./views/record.js";
import { mountSettings } from "./views/settings.js";
import { mountSetup } from "./views/setup.js";

initTheme();

const sidebar = h("nav.sidebar", { "aria-label": T.nav.records });
const main = h("main.main");
const noticeSlot = h("div");
document.getElementById("app").append(h("div.shell", null, sidebar, main), noticeSlot);

const MOUNT = { home: mountHome, record: mountRecord, settings: mountSettings, setup: mountSetup };
let mounted = null;

function mountMain() {
  mounted?.destroy?.();
  main.scrollTop = 0;
  mounted = MOUNT[get().view](main);
}

function renderNotice() {
  const { notice } = get();
  clear(noticeSlot);
  if (notice) {
    noticeSlot.append(
      h("div.notice", { role: "status" }, icon("exclamation", 20), h("span", null, notice),
        h("button.btn.btn--icon.btn--tiny.notice__close", { type: "button", "aria-label": T.common.close, title: T.common.close, onclick: () => set({ notice: null }) }, icon("x", 16))),
    );
  }
}

// Перерисовывается только затронутая часть: список, главная область или уведомление.
subscribe((keys) => {
  const has = (...names) => names.some((n) => keys.includes(n));
  if (has("records", "selectedId", "view", "progress", "query")) renderSidebar(sidebar);
  // Новая версия той же записи (правка говорящих) обновляется на месте: плеер, прокрутка и вопросы остаются.
  const remount = has("view", "selectedId") || (has("current") && !mounted?.replace?.(get().current));
  if (remount) mountMain();
  else if (has("records", "progress", "setup", "setupProgress")) mounted?.update?.(keys);
  if (has("notice")) renderNotice();
});

async function start() {
  renderSidebar(sidebar);
  mountMain();
  await listen("state", actions.onState);
  await listen("progress", actions.onProgress);
  await listen("setup", actions.onSetup);
  await listen("ask_stage", actions.onAskStage);
  await listenDrop((paths) => paths.length && actions.uploadMany(paths));
  try {
    set({ records: await api.list() });
    await actions.setupBoot();
  } catch (e) {
    set({ notice: String(e?.message ?? e) });
  }
}

start();
