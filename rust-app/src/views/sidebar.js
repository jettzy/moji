// Левая колонка: добавление записи, список, переход в настройки.

import { h, clear, formatDate, formatDuration, STATUS_TEXT, STAGE_TEXT } from "../ui.js";
import { icon } from "../icons.js";
import brandUrl from "../logo.png";
import { get, set } from "../state.js";
import { actions } from "../actions.js";
import { T } from "../strings.js";
import { attachPurr } from "../purr.js";

/** Логотип приложения: тот же кот, что в иконке (PNG 96 px для чёткости на экранах с масштабом). */
function brandMark() {
  const el = h("img.brand-mark", { alt: "", "aria-hidden": "true", draggable: "false" });
  el.src = brandUrl;
  return el;
}

/** Кот мурлычет и пускает волны по нажатию; название рядом ведёт на главную. */
function catButton() {
  const btn = h("button.brand-cat", { type: "button", "aria-label": T.nav.purr, title: T.nav.purr }, brandMark());
  attachPurr(btn, btn);
  return btn;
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
let skeleton = null;

/** Для поиска: без регистра, «ё» как «е». */
const normalize = (text) => String(text).toLocaleLowerCase("ru").replaceAll("ё", "е");

/** Шапка, кнопка добавления и поле поиска создаются один раз, чтобы поле не теряло фокус при вводе. */
function buildSkeleton(root) {
  const input = h("input.field.search__input", {
    type: "search",
    placeholder: T.nav.searchPlaceholder,
    "aria-label": T.nav.searchLabel,
    autocomplete: "off",
    oninput: (e) => set({ query: e.target.value }),
    onkeydown: (e) => {
      if (e.key === "Escape" && input.value) {
        e.preventDefault();
        input.value = "";
        set({ query: "" });
      }
    },
  });
  const clearBtn = h("button.btn.btn--icon.btn--tiny.search__clear", {
    type: "button",
    hidden: true,
    "aria-label": T.nav.searchClear,
    title: T.nav.searchClear,
    onclick: () => {
      input.value = "";
      set({ query: "" });
      input.focus();
    },
  }, icon("x", 16));
  const search = h("div.sidebar__search", { hidden: true },
    h("span.search__icon", null, icon("magnifying-glass", 18)),
    input,
    clearBtn,
  );
  const list = h("div.sidebar__list");
  clear(root).append(
    h("div.sidebar__head", null,
      h("div.sidebar__brand", null,
        catButton(),
        h("button.sidebar__name.t-title-20", { type: "button", onclick: actions.home }, T.app),
      ),
      h("button.btn.btn--icon", { type: "button", "aria-label": T.nav.settings, title: T.nav.settings, onclick: actions.settings }, icon("gear", 20)),
    ),
    h("div.sidebar__add", null,
      h("button.btn.btn--primary.btn--block", { type: "button", onclick: actions.pickAndUpload }, icon("plus", 20), T.nav.addRecord),
    ),
    search,
    list,
  );
  return { search, input, clearBtn, list };
}

/** Список пересобирается только при изменении состава, выбора или запроса; ход обработки правит текст на месте. */
export function renderSidebar(root) {
  const state = get();
  if (!skeleton || !root.contains(skeleton.list)) {
    skeleton = buildSkeleton(root);
    signature = "";
  }
  const query = normalize(state.query.trim());
  const next = JSON.stringify([state.view, state.selectedId, query, state.records.map((r) => [r.id, r.name, r.status, r.created_at])]);
  if (next === signature) {
    for (const meta of state.records) {
      const el = root.querySelector(`.item__line[data-id="${meta.id}"]`);
      const text = el && lineText(meta, state.progress[meta.id]);
      if (el && el.textContent !== text) el.textContent = text;
    }
    return;
  }
  signature = next;

  const { search, input, clearBtn, list } = skeleton;
  search.hidden = !state.records.length;
  if (input.value !== state.query) input.value = state.query;
  clearBtn.hidden = !state.query;

  const shown = query ? state.records.filter((r) => normalize(r.name).includes(query)) : state.records;
  const running = shown.filter((r) => r.status === "processing" || r.status === "queued");
  const rest = shown.filter((r) => r.status !== "processing" && r.status !== "queued");

  clear(list);
  if (running.length) {
    list.append(h("div.list-title.t-caption", null, T.nav.inProgress), ...running.map((m) => item(m, state)));
  }
  if (rest.length) {
    list.append(h("div.list-title.t-caption", null, T.nav.records), ...rest.map((m) => item(m, state)));
  }
  if (!state.records.length) {
    list.append(h("p.muted.t-subtitle.sidebar__empty", null, T.nav.noRecords));
  } else if (!shown.length) {
    list.append(h("p.muted.t-subtitle.sidebar__empty", { role: "status" }, T.nav.noResults(state.query.trim())));
  }
}
