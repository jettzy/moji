// Левая колонка: добавление записи, список, переход в настройки.

import { h, clear, formatDate, formatDuration, STATUS_TEXT, STAGE_TEXT } from "../ui.js";
import { icon } from "../icons.js";
import brandSvg from "../../src-tauri/icons-source/icon.svg?raw";
import { get } from "../state.js";
import { actions } from "../actions.js";
import { T } from "../strings.js";

/** Логотип приложения: тот же SVG, из которого собраны иконки (встроен в код, а не грузится по адресу, чтобы не застрять в кэше). */
function brandMark() {
  const el = h("span.brand-mark", { "aria-hidden": "true" });
  el.innerHTML = brandSvg;
  return el;
}

const DOT = { queued: "", processing: "blue dot--pulse", done: "green", error: "red", interrupted: "yellow" };

function lineText(meta, progress) {
  let line;
  if (meta.status === "processing") {
    const stage = progress ? STAGE_TEXT[progress.stage] : STATUS_TEXT.processing;
    line = `${stage}${progress?.percent != null ? ` · ${progress.percent}%` : ""}`;
  } else if (meta.status === "done") {
    line = [formatDate(meta.created_at), formatDuration(meta.duration_sec)].filter(Boolean).join(" · ");
  } else {
    line = STATUS_TEXT[meta.status];
  }
  return line;
}

function item(meta, state) {
  const active = state.view === "record" && state.selectedId === meta.id;
  const line = lineText(meta, state.progress[meta.id]);

  return h(
    "button.item",
    { type: "button", "aria-current": active ? "true" : "false", onclick: () => actions.open(meta.id) },
    h("span.item__name", { title: meta.name }, meta.name),
    h("span.item__meta.t-subtitle", null, h("span", { className: `dot dot--${DOT[meta.status]}` }), h("span.item__line", { "data-id": meta.id }, line)),
  );
}

let signature = "";

/** Список пересобирается только при изменении состава или выбора; ход обработки правит текст на месте. */
export function renderSidebar(root) {
  const state = get();
  const next = JSON.stringify([state.view, state.selectedId, state.records.map((r) => [r.id, r.name, r.status, r.created_at])]);
  if (next === signature) {
    for (const meta of state.records) {
      const el = root.querySelector(`.item__line[data-id="${meta.id}"]`);
      const text = el && lineText(meta, state.progress[meta.id]);
      if (el && el.textContent !== text) el.textContent = text;
    }
    return;
  }
  signature = next;
  const running = state.records.filter((r) => r.status === "processing" || r.status === "queued");
  const rest = state.records.filter((r) => r.status !== "processing" && r.status !== "queued");

  clear(root);
  root.append(
    h(
      "div.sidebar__head",
      null,
      h("button.sidebar__brand", { type: "button", onclick: actions.home },
        brandMark(),
        h("span.t-title-20", null, T.app),
      ),
      h("button.btn.btn--icon", { type: "button", "aria-label": T.nav.settings, title: T.nav.settings, onclick: actions.settings }, icon("gear", 20)),
    ),
    h("div.sidebar__add", null,
      h("button.btn.btn--primary.btn--block", { type: "button", onclick: actions.pickAndUpload }, icon("plus", 20), T.nav.addRecord),
    ),
  );

  const list = h("div.sidebar__list");
  if (running.length) {
    list.append(h("div.list-title.t-caption", null, T.nav.inProgress), ...running.map((m) => item(m, state)));
  }
  if (rest.length) {
    list.append(h("div.list-title.t-caption", null, T.nav.records), ...rest.map((m) => item(m, state)));
  }
  if (!state.records.length) {
    list.append(h("p.muted.t-subtitle.sidebar__empty", null, T.nav.noRecords));
  }
  root.append(list);
}
