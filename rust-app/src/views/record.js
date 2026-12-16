// Карточка записи: текст по говорящим, плеер и вопросы с отрезками.

import { h, clear, formatTime, formatDate, formatDuration, speakerColor, speakerName, emptyState } from "../ui.js";
import { T } from "../strings.js";
import { contextMenu, menuButton } from "../controls.js";
import { createTextSearch } from "./textsearch.js";
import { createSelectionAsk } from "./selection-ask.js";
import { icon } from "../icons.js";
import { get, subscribe } from "../state.js";
import { audioUrl, inTauri } from "../api.js";
import { actions, notify } from "../actions.js";
import { createPlayer } from "./player.js";
import { groupSentences } from "../sentences.js";
import { queueCard, queueSignature, patchQueueCard } from "./home.js";

const speakerStyle = (n) => {
  const c = speakerColor(n);
  return `--accent: var(--accent-${c}); --accent-bg: var(--accent-${c}-background)`;
};

/** Показывается, пока расшифровки нет: загрузка, очередь, ошибка или прерывание. */
function stateCard(meta, progress) {
  if (meta.status === "queued" || meta.status === "processing") {
    return h("div.cards", null, queueCard(meta, progress));
  }
  const failed = meta.status === "error";
  return emptyState({
    iconName: failed ? "exclamation" : "pause",
    tone: failed ? "error" : "",
    title: failed ? T.record.failedTitle : T.record.interruptedTitle,
    text: failed ? meta.error ?? T.record.failedUnknown : T.record.interruptedText,
    actions: [
      h("button.btn.btn--primary", { type: "button", onclick: () => actions.retry(meta.id) }, icon("arrow-rotate", 18), T.record.retry),
      h("button.btn.btn--danger", { type: "button", onclick: () => actions.remove(meta.id) }, icon("bin", 18), T.record.remove),
    ],
  });
}

/** Определение говорящих включено в настройках (до загрузки настроек считаем, что включено). */
const diarizeOn = () => get().settings?.diarize ?? true;

/** Название записи с кнопкой «Переименовать»: поле открывается на месте, Enter сохраняет, Esc отменяет. */
function titleBlock(meta) {
  const title = h("h1.t-title-24.record-title", null, meta.name);
  const edit = h("button.btn.btn--icon.btn--tiny.record-title__edit", { type: "button", "aria-label": T.record.rename, title: T.record.rename }, icon("pencil", 16));
  const row = h("div.record-title-row", null, title, edit);

  edit.addEventListener("click", () => {
    const input = h("input.field.record-title__input.t-title-24", { type: "text", value: title.textContent, maxlength: 200, "aria-label": T.record.renameLabel });
    let finished = false;
    const finish = async (save) => {
      if (finished) return;
      finished = true;
      const next = input.value.trim();
      if (save && next && next !== title.textContent) {
        const name = await actions.renameRecord(meta.id, next);
        if (name) title.textContent = name;
      }
      row.replaceChildren(title, edit);
      edit.focus();
    };
    input.addEventListener("keydown", (e) => {
      if (e.key !== "Enter" && e.key !== "Escape") return;
      // Без этого Enter «долетает» до кнопки с карандашом, на которую уходит фокус, и поле открывается снова.
      e.preventDefault();
      finish(e.key === "Enter");
    });
    input.addEventListener("blur", () => finish(true));
    row.replaceChildren(input);
    input.focus();
    input.select();
  });
  return row;
}

/**
 * Подсказка, что говорящих разметила программа. Нужна, пока пользователь не освоился, а в окне
 * 1180×760 съедает место у текста, поэтому её можно скрыть (запоминается в этом браузере).
 */
const HINT_KEY = "speakers-hint-hidden";
function hintHidden() {
  try {
    return localStorage.getItem(HINT_KEY) === "1";
  } catch {
    return false;
  }
}

function speakersHint() {
  const el = h("p.speakers__hint.t-subtitle.muted", null, T.record.speakersHint,
    h("button.btn.btn--icon.btn--tiny.speakers__hint-close", {
      type: "button",
      "aria-label": T.record.speakersHintClose,
      title: T.record.speakersHintClose,
      onclick: () => {
        try {
          localStorage.setItem(HINT_KEY, "1");
        } catch {
          // Без хранилища подсказка просто вернётся при следующем открытии.
        }
        el.remove();
      },
    }, icon("x", 16)),
  );
  return el;
}

/** `detect` — кнопка «Определить говорящих» для готовой записи без разметки (или `null`). */
function header(meta, extra, detect = null) {
  const chips = [
    h("span.chip", null, formatDate(meta.created_at)),
    meta.duration_sec != null && h("span.chip", null, formatDuration(meta.duration_sec)),
    meta.language && h("span.chip", null, meta.language.toUpperCase()),
    h("span.chip", null, `Whisper ${meta.model}`),
    ...extra,
  ];
  const done = meta.status === "done";
  return h(
    "div.record-head",
    null,
    h("div.record-head__text", null,
      titleBlock(meta),
      h("div.record-head__meta.t-subtitle", null, chips),
    ),
    h("div.record-head__actions", null,
      done && detect,
      done && h("button.btn", { type: "button", onclick: () => actions.copyText(meta.id) }, icon("copy", 18), T.record.copy),
      done && menuButton({
        button: h("button.btn", { type: "button" }, icon("download", 18), T.record.save, icon("chevron-down", 16)),
        label: T.record.save,
        items: [
          { key: "txt", label: T.record.saveTxt, hint: T.record.saveTxtHint },
          { key: "srt", label: T.record.saveSrt, hint: T.record.saveSrtHint },
        ],
        onSelect: (format) => actions.exportAs(meta.id, format, meta.name),
      }),
      h("button.btn.btn--icon", { type: "button", "aria-label": T.record.remove, title: T.record.remove, onclick: () => actions.remove(meta.id) }, icon("bin", 20)),
    ),
  );
}

function askPanel(meta, player) {
  const log = h("div.ask__log");
  const input = h("input.field", { type: "text", placeholder: T.ask.placeholder, autocomplete: "off", "aria-label": T.ask.label });
  const clearBtn = h("button.btn.btn--icon.btn--tiny", { type: "button", hidden: true, "aria-label": T.ask.clear, title: T.ask.clear, onclick: () => actions.clearChat(meta.id) }, icon("bin", 16));
  const send = h("button.btn.btn--primary.btn--send", { type: "submit", "aria-label": T.ask.send, title: T.ask.send }, icon("arrow-up", 20));
  /** Ответ готовится: вопрос лежит в `asking` (общее состояние, переживает уход с записи). */
  const pending = () => get().asking[meta.id] ?? null;
  /** Помечает кнопку «Вопросы», если ответ пришёл при закрытом окне (задаётся ниже). */
  let newAnswerMark = () => {};

  const bubble = (msg) => {
    if (msg.role === "user") return h("div.bubble.bubble--user", null, msg.text);
    return h(
      "div.bubble.bubble--bot",
      null,
      h("div", null, msg.text),
      msg.hits?.length
        ? h("div.hits", null,
            h("div.hits__title.t-caption", null, msg.general ? T.ask.hitsGeneral : T.ask.hitsFound),
            msg.hits.map((hit) =>
              h("div.hit", { style: hit.speaker != null ? speakerStyle(hit.speaker) : "" },
                h("button.hit__main", { type: "button", onclick: () => player.playFrom(hit.start_ms), title: T.ask.listen },
                  h("span.hit__time.t-subtitle", null, formatTime(hit.start_ms)),
                  h("span.hit__text.t-subtitle", null, hit.text),
                ),
                h("button.btn.btn--icon.btn--tiny", { type: "button", "aria-label": T.ask.clip, title: T.ask.clipHint, onclick: () => actions.clip(meta.id, hit.start_ms, hit.end_ms) }, icon("scissors", 16)),
              ),
            ),
          )
        : null,
      msg.note && h("div.bubble__note.t-subtitle", null, msg.note),
    );
  };

  /** Пузырь ожидания: бегущие точки, этап («Запускаю модель») и кнопка «Остановить». */
  let stageEl = null;
  let hintEl = null;
  /** Подпись этапа; для длинной записи — часть и оценка, сколько осталось. */
  const stageText = (p) => {
    if (!p.part) return T.ask.stage[p.stage] ?? T.ask.searching;
    const [i, n] = p.part;
    let text = T.ask.readingPart(i, n);
    if (i >= 2 && p.firstPartAt) {
      const left = Math.round(((p.at - p.firstPartAt) / (i - 1)) * (n - i + 1) / 60000);
      if (left >= 1) text += ` · ${T.ask.remaining(left)}`;
    }
    return text;
  };
  const paintStage = (p) => {
    if (stageEl) stageEl.textContent = stageText(p);
    if (hintEl) hintEl.hidden = !p.long;
  };
  const statusBubble = (p) => {
    stageEl = h("span.t-subtitle.muted");
    hintEl = h("div.bubble__note.t-subtitle.bubble__hint", { hidden: true }, T.ask.longHint);
    paintStage(p);
    return h("div.bubble.bubble--bot.bubble--status", { role: "status", "aria-live": "polite" },
      h("span.bubble--typing", null, h("i"), h("i"), h("i")),
      stageEl,
      h("button.btn.btn--small", { type: "button", onclick: stop }, icon("x", 16), T.ask.stop),
      hintEl,
    );
  };

  const empty = () =>
    h("div.ask__empty", null,
      h("p", null, T.ask.empty),
    );

  /**
   * `toAnswer`: после нового ответа ленту ставим так, чтобы сверху был вопрос и начало ответа.
   * Прокрутка в самый низ показывала бы конец длинного ответа, а начало приходилось бы искать.
   */
  function paint({ toAnswer = false } = {}) {
    clear(log);
    const messages = get().chats[meta.id] ?? [];
    const p = pending();
    clearBtn.hidden = !messages.length || Boolean(p);
    send.disabled = Boolean(p);
    stageEl = hintEl = null;
    if (!messages.length && !p) log.append(empty());
    else log.append(...messages.map(bubble));
    if (p) log.append(statusBubble(p));
    const scroll = () => {
      const question = toAnswer ? [...log.querySelectorAll(".bubble--user")].at(-1) : null;
      if (question) log.scrollTop += question.getBoundingClientRect().top - log.getBoundingClientRect().top - 8;
      else log.scrollTop = log.scrollHeight;
    };
    scroll();
    // Высота пузыря ожидания устанавливается после раскладки: докручиваем ещё раз.
    requestAnimationFrame(scroll);
  }

  /** Останавливает ответ: вопрос убирается из истории и возвращается в поле ввода. */
  function stop() {
    const question = actions.stopAsk(meta.id);
    if (question == null) return;
    input.value = question;
    input.focus();
  }

  function submit(question) {
    question = question.trim();
    if (!question || pending()) return;
    input.value = "";
    actions.ask(meta.id, question);
  }

  // Панель перерисовывается от общего состояния: вопрос, этап, ответ, очистка истории.
  // Этап меняется часто, поэтому для него правится только подпись пузыря ожидания.
  let shownMessages = get().chats[meta.id];
  let wasPending = Boolean(pending());
  const unsubscribe = subscribe((keys) => {
    if (!keys.includes("chats") && !keys.includes("asking")) return;
    const messages = get().chats[meta.id];
    const p = pending();
    if (messages === shownMessages && Boolean(p) === wasPending) {
      if (p) paintStage(p);
      return;
    }
    const answered = wasPending && !p && (messages?.length ?? 0) > (shownMessages?.length ?? 0);
    shownMessages = messages;
    wasPending = Boolean(p);
    paint({ toAnswer: answered });
    if (answered) newAnswerMark();
  });

  const form = h("form.ask__form", { onsubmit: (e) => { e.preventDefault(); submit(input.value); } }, input, send);
  paint();
  actions.loadChat(meta.id);

  // В узком окне (до 1200 px) панель вопросов — всплывающее окно справа снизу, открывается кнопкой «Вопросы».
  // В широком окне эти кнопки скрыты стилями, панель стоит второй колонкой.
  const narrow = window.matchMedia("(max-width: 1200px)");
  const minBtn = h("button.btn.btn--icon.btn--tiny.ask__popup-only", { type: "button", onclick: () => setMinimized(!aside.classList.contains("ask-popup--min")) });
  const closeBtn = h("button.btn.btn--icon.btn--tiny.ask__popup-only", { type: "button", "aria-label": T.ask.close, title: T.ask.close, onclick: () => closePopup() }, icon("x", 16));
  // «Наверх» есть и в ленте вопросов: у неё своя прокрутка, как у текста расшифровки.
  const logToTop = h("button.btn.btn--icon.to-top.to-top--ask", { type: "button", hidden: true, "aria-label": T.record.toTop, title: T.record.toTop, onclick: () => log.scrollTo({ top: 0, behavior: "smooth" }) }, icon("chevron-up", 20));
  log.addEventListener("scroll", () => { logToTop.hidden = log.scrollTop < 300; });
  // Ручка на верхней кромке: тянется вверх и вниз; если дотянуть почти до низа, панель сворачивается до строки ввода.
  const grip = h("div.ask__grip.ask__popup-only", { role: "separator", "aria-orientation": "horizontal", "aria-label": T.ask.resize, title: T.ask.resize, tabIndex: 0 });
  const aside = h("aside.panel.panel--sticky.ask-popup", null,
    grip,
    h("div.ask", null, h("div.ask__head", null, h("h2.t-title-20", null, T.ask.title), h("div.ask__tools", null, clearBtn, minBtn, closeBtn)), log, form, logToTop));
  // Кнопка открывает панель и пропадает, пока панель открыта; возвращается, когда панель закрыли совсем.
  const fab = h("button.btn.btn--primary.ask-fab", { type: "button", "aria-expanded": "false", onclick: () => openPopup() }, icon("chat-bubbles", 20), h("span", null, T.ask.open), h("i.ask-fab__dot", { title: T.ask.newAnswer }));

  const isOpen = () => aside.classList.contains("ask-popup--open");
  const isMin = () => aside.classList.contains("ask-popup--min");

  // Сколько места сверху нельзя занимать: плеер, шапка текста (поиск, говорящие, «Определить заново») и ещё строка текста.
  // Подсказку про говорящих не считаем: при прокрутке она прячется.
  let reserve = 320;
  /** Высота прокручиваемой области: в самом узком окне список записей лежит сверху, и она ниже окна. */
  let avail = window.innerHeight;
  const scrollerEl = () => document.querySelector(".player")?.closest(".page")?.parentElement ?? null;
  const syncReserve = () => {
    const scroller = scrollerEl();
    if (scroller) {
      avail = scroller.clientHeight;
      document.documentElement.style.setProperty("--ask-avail", `${avail}px`);
    }
    const head = document.querySelector(".text-head");
    const pl = document.querySelector(".player");
    if (!head || !pl) return;
    const pad = parseFloat(getComputedStyle(pl.parentElement).paddingTop) || 0;
    // Высота шапки без подсказки: до нижней кромки последнего её элемента плюс нижний отступ.
    const last = [...head.children].filter((el) => !el.classList.contains("speakers__hint")).at(-1);
    const headH = last ? last.getBoundingClientRect().bottom - head.getBoundingClientRect().top + (parseFloat(getComputedStyle(head).paddingBottom) || 0) : head.offsetHeight;
    reserve = Math.round(pad + pl.offsetHeight + headH + 72);
    document.documentElement.style.setProperty("--ask-reserve", `${reserve}px`);
    // Резерв мог уточниться (страницу прокрутили, шапка встала на место): высоту выбираем заново, а не оставляем зажатой по старому.
    if (isOpen() && !isMin() && !aside.classList.contains("ask-popup--dragging")) applyHeight(panelH);
  };
  /** Высота окна нужна странице: кнопка «Наверх» текста поднимается над ним, чтобы окно её не закрывало. */
  const syncHeight = () => {
    syncReserve();
    document.documentElement.style.setProperty("--ask-h", isOpen() && narrow.matches ? `${aside.offsetHeight + 12}px` : "0px");
  };
  const sizeObserver = typeof ResizeObserver === "function" ? new ResizeObserver(syncHeight) : null;
  sizeObserver?.observe(aside);
  narrow.addEventListener("change", syncHeight);
  window.addEventListener("resize", syncHeight);

  // Высота панели: пока не меняли, действует стиль по умолчанию (половина окна). Выбор запоминается.
  const HEIGHT_KEY = "askPanelHeight";
  const MIN_H = 160;
  /** Ниже этой высоты при перетаскивании панель сворачивается. */
  const SNAP_MIN = 140;
  let panelH = 0;
  try {
    panelH = Number(localStorage.getItem(HEIGHT_KEY)) || 0;
  } catch {
    // Хранилище недоступно: высота действует до закрытия окна.
  }
  const maxH = () => Math.max(MIN_H, avail - reserve);
  const applyHeight = (px) => {
    if (isMin()) aside.style.height = "";
    else aside.style.height = px ? `${Math.round(Math.min(Math.max(px, 0), maxH()))}px` : "";
  };
  const saveHeight = () => {
    try {
      localStorage.setItem(HEIGHT_KEY, String(panelH));
    } catch {
      // Не страшно: в следующий раз панель откроется с высотой по умолчанию.
    }
  };
  grip.addEventListener("pointerdown", (e) => {
    e.preventDefault();
    syncReserve();
    const startMin = isMin();
    const startY = e.clientY;
    const startH = aside.offsetHeight;
    let h = startH;
    let moved = false;
    grip.setPointerCapture(e.pointerId);
    aside.classList.add("ask-popup--dragging");
    const move = (ev) => {
      if (Math.abs(ev.clientY - e.clientY) > 3) moved = true;
      h = Math.min(startH + (startY - ev.clientY), maxH());
      if (h < SNAP_MIN) {
        if (!isMin()) setMinimized(true);
        return;
      }
      if (isMin()) setMinimized(false);
      applyHeight(h);
    };
    let finished = false;
    const up = () => {
      if (finished) return;
      finished = true;
      grip.removeEventListener("pointermove", move);
      aside.classList.remove("ask-popup--dragging");
      if (isMin()) {
        if (startMin && !moved) setMinimized(false);
        return;
      }
      panelH = Math.min(Math.max(h, MIN_H), maxH());
      applyHeight(panelH);
      saveHeight();
    };
    grip.addEventListener("pointermove", move);
    grip.addEventListener("pointerup", up, { once: true });
    grip.addEventListener("pointercancel", up, { once: true });
    // Если указатель потерян (окно потеряло фокус, отпустили за пределами окна), перетаскивание всё равно заканчивается.
    grip.addEventListener("lostpointercapture", up, { once: true });
  });
  grip.addEventListener("keydown", (e) => {
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    e.preventDefault();
    syncReserve();
    if (isMin()) {
      if (e.key === "ArrowUp") setMinimized(false);
      return;
    }
    const next = (panelH || aside.offsetHeight) + (e.key === "ArrowUp" ? 24 : -24);
    if (next < MIN_H) {
      setMinimized(true);
      return;
    }
    panelH = Math.min(next, maxH());
    applyHeight(panelH);
    saveHeight();
  });

  /** Если панель закрывает шапку текста (поиск, говорящие), прокручиваем страницу так, чтобы шапка встала под плеером. */
  function revealHead() {
    const head = document.querySelector(".text-head");
    const pl = document.querySelector(".player");
    const scroller = pl?.closest(".page")?.parentElement;
    if (!head || !scroller || !narrow.matches) return;
    const panelTop = scroller.getBoundingClientRect().bottom - aside.offsetHeight;
    if (head.getBoundingClientRect().bottom <= panelTop) return;
    const pad = parseFloat(getComputedStyle(pl.parentElement).paddingTop) || 0;
    const delta = head.getBoundingClientRect().top - scroller.getBoundingClientRect().top - pad - pl.offsetHeight;
    if (delta > 1) scroller.scrollBy({ top: delta, behavior: "smooth" });
  }

  function setMinimized(on) {
    aside.classList.toggle("ask-popup--min", on);
    applyHeight(panelH);
    const label = on ? T.ask.expand : T.ask.minimize;
    minBtn.setAttribute("aria-label", label);
    minBtn.title = label;
    minBtn.replaceChildren(icon(on ? "chevron-up" : "chevron-down", 16));
    if (!on) log.scrollTop = log.scrollHeight;
  }
  function openPopup() {
    syncReserve();
    aside.classList.add("ask-popup--open");
    fab.setAttribute("aria-expanded", "true");
    fab.hidden = true;
    fab.classList.remove("ask-fab--new");
    setMinimized(false);
    syncHeight();
    revealHead();
    requestAnimationFrame(() => input.focus({ preventScroll: true }));
  }
  function closePopup() {
    aside.classList.remove("ask-popup--open");
    fab.setAttribute("aria-expanded", "false");
    fab.hidden = false;
    syncHeight();
    fab.focus();
  }
  const onKey = (e) => {
    if (e.key === "Escape" && narrow.matches && aside.classList.contains("ask-popup--open") && !document.querySelector(".menu, .modal")) closePopup();
  };
  document.addEventListener("keydown", onKey);
  setMinimized(false);
  newAnswerMark = () => {
    if (!aside.classList.contains("ask-popup--open")) fab.classList.add("ask-fab--new");
  };

  /** Вопрос по цитате: открывает панель (в узком окне), кладёт цитату в поле и ставит курсор в конец. */
  function askAbout(quote) {
    if (narrow.matches) {
      if (!isOpen()) openPopup();
      else if (isMin()) setMinimized(false);
    }
    input.value = T.ask.quote(quote);
    requestAnimationFrame(() => {
      input.focus({ preventScroll: true });
      input.setSelectionRange(input.value.length, input.value.length);
    });
  }

  return {
    el: aside,
    fab,
    askAbout,
    destroy() {
      unsubscribe();
      document.removeEventListener("keydown", onKey);
      narrow.removeEventListener("change", syncHeight);
      window.removeEventListener("resize", syncHeight);
      sizeObserver?.disconnect();
      document.documentElement.style.removeProperty("--ask-h");
      document.documentElement.style.removeProperty("--ask-reserve");
      document.documentElement.style.removeProperty("--ask-avail");
    },
  };
}

export function mountRecord(root) {
  const state = get();
  const { current } = state;
  clear(root);

  if (!current) {
    root.append(h("div.page", null, h("p.muted", null, T.record.loading)));
    return { update() {}, destroy() {} };
  }

  let { meta } = current;
  const { transcript } = current;
  if (meta.status !== "done" || !transcript) {
    const slot = h("div");
    root.append(h("div.page", null, header(meta, []), slot));
    const update = () => {
      const now = get().records.find((r) => r.id === meta.id) ?? meta;
      const progress = get().progress[meta.id];
      const card = slot.querySelector(".card--queue");
      if (card && card.dataset.sig === queueSignature(now, progress)) return patchQueueCard(card, now, progress);
      clear(slot).append(stateCard(now, progress));
    };
    update();
    return { update, destroy() {} };
  }

  // Готовая запись. Плеер, панель вопросов и рамка текста создаются один раз; реплики, метки говорящих
  // и шапка собираются в `build` и пересобираются на месте, когда разметка говорящих меняется (O1.1):
  // воспроизведение, прокрутка и вопросы при этом не сбрасываются.
  const durationMs = Math.round((meta.duration_sec ?? 0) * 1000) || (transcript.segments.at(-1)?.end_ms ?? 0);
  let speakerIds = [];
  // Имена говорящих правятся на месте: метки обновляются без перерисовки экрана и плеера.
  let names = [];
  let labels = [];
  let sentences = [];
  let textEls = [];
  let rows = [];
  let headEl = null;
  let activeIndex = -1;

  const label = (n, tag = "span.seg__who.t-subtitle") => {
    const el = h(tag, null, speakerName(n, names));
    labels.push({ n, el });
    return el;
  };
  const refreshLabels = () => labels.forEach(({ n, el }) => { el.textContent = speakerName(n, names); });

  // Говорящих размечает программа и может ошибиться (N2): метку можно переименовать или
  // объединить с другой, реплику — отдать другому говорящему, разметку — пересчитать.
  function speakerTag(n) {
    const text = label(n, "span");
    const tag = h("button.speaker-tag.t-subtitle", { type: "button", style: speakerStyle(n), title: T.record.renameSpeaker }, text, icon("chevron-down", 16));
    menuButton({
      button: tag,
      label: T.record.speakerMenu(speakerName(n, names)),
      items: () => [
        { key: "rename", label: T.record.speakerRename },
        ...speakerIds.filter((o) => o !== n).map((o) => ({ key: `merge:${o}`, label: T.record.speakerMerge(speakerName(o, names)), hint: T.record.speakerMergeHint })),
      ],
      onSelect: (key) => {
        if (key === "rename") rename();
        else actions.editSpeakers(meta.id, { kind: "merge", from: n, into: Number(key.split(":")[1]) });
      },
    });
    const rename = () => {
      const input = h("input.speaker-tag__input.t-subtitle", { type: "text", maxlength: 60, value: names[n] ?? "", placeholder: speakerName(n), "aria-label": T.record.speakerName(speakerName(n)), style: speakerStyle(n) });
      let finished = false;
      const finish = async (save) => {
        if (finished) return;
        finished = true;
        // Закончили клавишей — фокус возвращается на метку; ушли щелчком в другое место — не отнимаем его.
        const refocus = document.activeElement === input;
        if (save) {
          const next = [...names];
          while (next.length <= n) next.push("");
          next[n] = input.value;
          const saved = await actions.renameSpeakers(meta.id, next);
          if (saved) names.splice(0, names.length, ...saved);
          refreshLabels();
        }
        input.replaceWith(tag);
        if (refocus) tag.focus();
      };
      input.addEventListener("keydown", (e) => {
        if (e.key !== "Enter" && e.key !== "Escape") return;
        // Без этого Enter «долетает» до метки, на которую уходит фокус, и открывает её меню.
        e.preventDefault();
        finish(e.key === "Enter");
      });
      input.addEventListener("blur", () => finish(true));
      tag.replaceWith(input);
      input.focus();
      input.select();
    };
    return tag;
  }

  /**
   * Разметка говорящих заново (`speakers` — точное число или `null`). Долго: звук читается заново.
   * Пока идёт, кнопки показывают ход и второй запуск невозможен. Кнопки пересоздаются вместе с шапкой,
   * поэтому их вид задаёт `paintDetect` по общему флагу, а не каждая кнопка сама.
   */
  let detecting = false;
  let detectButtons = [];
  const paintDetect = () => detectButtons.forEach(({ btn, idle }) => {
    btn.disabled = detecting;
    btn.replaceChildren(...(detecting ? [icon("arrow-rotate", 16), T.record.redetecting] : idle()));
  });
  async function detect(speakers) {
    if (detecting) return;
    detecting = true;
    paintDetect();
    await actions.rediarize(meta.id, speakers);
    detecting = false;
    paintDetect();
  }
  function registerDetect(btn, idle) {
    detectButtons.push({ btn, idle });
    paintDetect();
    return btn;
  }

  /** Пересчёт разметки говорящих: автоматически или с известным числом людей. */
  const redetectButton = () => registerDetect(menuButton({
    button: h("button.btn.btn--small", { type: "button", title: T.record.redetectHint }),
    label: T.record.redetectMenu,
    items: () => [
      { key: "auto", label: T.record.redetectAuto, hint: T.record.redetectHint },
      ...[1, 2, 3, 4, 5, 6].map((k) => ({ key: String(k), label: T.record.redetectCount(k) })),
    ],
    onSelect: (key) => detect(key === "auto" ? null : Number(key)),
  }), () => [icon("arrow-rotate", 16), T.record.redetect]);

  /** «Определить говорящих» в шапке записи, где разметки ещё нет: размечает готовый текст, не расшифровывая заново (O1.3). */
  const detectButton = () => registerDetect(
    h("button.btn", { type: "button", title: T.record.detectSpeakersHint, onclick: () => detect(null) }),
    () => [icon("person", 18), T.record.detectSpeakers],
  );

  const player = createPlayer({ durationMs, waitForSource: inTauri, onTime: (ms) => highlight(ms, true), onError: notify });

  /**
   * Слежение за звучащей фразой (O1.5). Пользователь сам прокрутил текст — слежение выключается
   * и появляется «К текущему месту». Включается снова этой кнопкой, щелчком по фразе или отрезку
   * в ответе, а также само, когда звучащая фраза снова на виду.
   */
  let following = true;
  const toCurrent = h("button.btn.btn--primary.btn--small.to-current", { type: "button", hidden: true, onclick: () => follow() }, icon("musical-note", 16), T.record.toCurrent);
  const syncToCurrent = () => {
    toCurrent.hidden = following || activeIndex < 0;
  };
  function follow() {
    following = true;
    syncToCurrent();
    rows[activeIndex]?.scrollIntoView({ block: "center", behavior: "smooth" });
  }
  const rowVisible = (row) => {
    const box = scrollerOf().getBoundingClientRect();
    const r = row.getBoundingClientRect();
    return r.top >= box.top && r.bottom <= box.bottom;
  };
  /** Переход к моменту по щелчку: слежение включается, текст едет за звуком. */
  const playFrom = (ms) => {
    following = true;
    syncToCurrent();
    player.playFrom(ms);
  };

  /** Подсвечивает фразу, которая звучит; `auto` — прокрутить к ней, если слежение включено. */
  function highlight(ms, auto) {
    const i = sentences.findIndex((s) => ms >= s.start_ms && ms < s.end_ms);
    if (i === activeIndex) return;
    rows[activeIndex]?.classList.remove("seg--active");
    activeIndex = i;
    rows[i]?.classList.add("seg--active");
    if (auto && rows[i]) {
      if (following) rows[i].scrollIntoView({ block: "nearest", behavior: "smooth" });
      else if (rowVisible(rows[i])) following = true;
    }
    syncToCurrent();
  }

  const transcriptEl = h("div.transcript");
  const toTop = h("button.btn.btn--icon.to-top", { type: "button", hidden: true, "aria-label": T.record.toTop, title: T.record.toTop, onclick: () => scrollerOf().scrollTo({ top: 0, behavior: "smooth" }) }, icon("chevron-up", 20));
  /** Что прокручивается: список реплик в широком окне, вся страница в узком. */
  const scrollerOf = () => (getComputedStyle(transcriptEl).overflowY === "auto" ? transcriptEl : root);
  const syncToTop = () => {
    toTop.hidden = scrollerOf().scrollTop < 300;
  };
  transcriptEl.addEventListener("scroll", syncToTop);
  root.addEventListener("scroll", syncToTop);

  // Прокрутку самим пользователем отличаем от автоматической по вводу: колесо, касание, полоса
  // прокрутки, клавиши. Прокрутка ленты вопросов и меню слежение не трогает.
  const inText = (target) => transcriptEl.contains(target) || target === transcriptEl
    || (scrollerOf() === root && !target.closest?.(".ask-popup, .menu, .modal"));
  const userScroll = (e) => {
    if (!following || activeIndex < 0 || !inText(e.target)) return;
    following = false;
    syncToCurrent();
  };
  const SCROLL_KEYS = ["PageUp", "PageDown", "ArrowUp", "ArrowDown", "Home", "End"];
  const onUserKey = (e) => {
    if (SCROLL_KEYS.includes(e.key) && !e.target.closest?.("input, textarea, [role=slider], [role=separator], .menu")) userScroll(e);
  };
  // Щелчок по самой прокручиваемой области (не по реплике) — это полоса прокрутки.
  const onUserPointer = (e) => {
    if (e.target === transcriptEl || e.target === root) userScroll(e);
  };
  root.addEventListener("wheel", userScroll, { passive: true });
  root.addEventListener("touchmove", userScroll, { passive: true });
  root.addEventListener("keydown", onUserKey);
  root.addEventListener("pointerdown", onUserPointer);

  const search = createTextSearch({
    onJump: (mark) => mark.scrollIntoView({ block: "center", behavior: "smooth" }),
  });
  // Ctrl+F ищет по тексту записи, а не открывает поиск окна.
  const onKeydown = (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
      e.preventDefault();
      search.focus();
    }
  };
  document.addEventListener("keydown", onKeydown);

  // В узком окне плеер прилипает к верху, а шапка текста встаёт под него.
  const syncPlayerHeight = () => root.style.setProperty("--player-h", `${player.el.offsetHeight}px`);
  const sizeObserver = typeof ResizeObserver === "function" ? new ResizeObserver(syncPlayerHeight) : null;
  sizeObserver?.observe(player.el);
  // Как только шапка текста прилипла к плееру, подсказку про говорящих прячем: она занимает место.
  const playerSentinel = h("div.player-sentinel");
  const headSentinel = h("div.player-sentinel");
  const searchRow = h("div.section-title.section-title--search", null, h("h2.t-title-20", null, T.record.textTitle), search.el);
  const textHead = h("div.text-head");
  let syncHint = () => {};
  let playerObserver = null;

  /** Собирает всё, что зависит от разметки говорящих: шапку записи, метки над текстом и реплики. */
  function build(record) {
    meta = record.meta;
    const segments = record.transcript.segments;
    speakerIds = [...new Set(segments.map((s) => s.speaker).filter((s) => s != null))].sort((a, b) => a - b);
    names = [...(meta.speaker_names ?? [])];
    labels = [];
    detectButtons = [];

    // Показываем целые предложения с диапазоном времени, а не обрывки сегментов whisper.
    sentences = groupSentences(segments);
    textEls = sentences.map((seg) => h("span.seg__text", null, seg.text));
    rows = sentences.map((seg, i) => {
      const row = h("button.seg", { type: "button", style: seg.speaker != null ? speakerStyle(seg.speaker) : "", onclick: () => { if (!window.getSelection()?.isCollapsed) return; playFrom(seg.start_ms); } },
        h("span.seg__time.t-subtitle", null, `${formatTime(seg.start_ms)}–${formatTime(seg.end_ms)}`),
        h("span", null,
          seg.speaker != null && label(seg.speaker),
          textEls[i],
        ),
      );
      if (speakerIds.length) {
        contextMenu({
          anchor: row,
          label: T.record.assignMenu,
          title: T.record.assignTitle,
          items: () => [
            ...speakerIds.filter((o) => o !== seg.speaker).map((o) => ({ key: String(o), label: speakerName(o, names) })),
            { key: "new", label: T.record.assignNew },
          ],
          onSelect: (key) => actions.editSpeakers(meta.id, {
            kind: "assign",
            start_ms: seg.start_ms,
            end_ms: seg.end_ms,
            speaker: key === "new" ? Math.max(...speakerIds) + 1 : Number(key),
          }),
        });
      }
      return row;
    });

    // Фокус был на реплике (меню с клавиатуры): после пересборки возвращаем его на ту же реплику.
    const focusedRow = rows.length ? [...transcriptEl.children].indexOf(document.activeElement) : -1;
    const scroller = scrollerOf();
    const top = scroller.scrollTop;
    transcriptEl.replaceChildren(...rows);
    scroller.scrollTop = top;
    rows[focusedRow]?.focus({ preventScroll: true });
    search.setItems(sentences.map((seg, i) => ({ el: textEls[i], text: seg.text })));

    // replaceChildren превращает null в текст «null», поэтому пустые части отбрасываем.
    textHead.replaceChildren(...[
      searchRow,
      speakerIds.length ? h("div.speakers", null, speakerIds.map(speakerTag), redetectButton()) : null,
      speakerIds.length && !hintHidden() ? speakersHint() : null,
    ].filter(Boolean));

    const extra = speakerIds.length ? [h("span.chip", null, icon("person", 16), T.record.speakersCount(speakerIds.length))] : [];
    const head = header(meta, extra, meta.speakers == null && !speakerIds.length && diarizeOn() ? detectButton() : null);
    headEl?.replaceWith(head);
    headEl = head;

    // Подсветка звучащей фразы переносится на новые реплики без прокрутки.
    activeIndex = -1;
    if (player.time() > 0) highlight(player.time(), false);
    else syncToCurrent();
  }

  build(current);

  audioUrl(meta.id).then((src) => src && player.setSource(src)).catch((e) => player.fail(String(e?.message ?? e)));

  const ask = askPanel(meta, { playFrom });
  const selectionAsk = createSelectionAsk({ container: transcriptEl, textEls: () => textEls, onAsk: (quote) => ask.askAbout(quote) });
  root.append(
    h("div.page.page--wide", null,
      headEl,
      playerSentinel,
      player.el,
      h("div.split", null,
        h("section.panel.panel--text", null,
          // Шапка остаётся на виду при прокрутке: в узком окне прокручивается вся страница.
          headSentinel,
          textHead,
          transcriptEl,
          toTop,
          toCurrent,
        ),
        ask.el,
      ),
      ask.fab,
      selectionAsk.el,
    ),
  );
  syncPlayerHeight();
  if (typeof IntersectionObserver === "function") {
    const pad = parseFloat(getComputedStyle(player.el.parentElement).paddingTop) || 0;
    // Прилипший плеер отступает от верха так же, как заголовок страницы, а щель над ним закрывается фоном.
    playerObserver = new IntersectionObserver(([entry]) => player.el.classList.toggle("player--stuck", !entry.isIntersecting), { root, rootMargin: `-${pad}px 0px 0px 0px` });
    playerObserver.observe(playerSentinel);
  }
  // Подсказка сворачивается, страница из-за этого укорачивается и браузер сдвигает прокрутку назад
  // на высоту подсказки. Без запаса порог переключался бы туда-сюда и страница тряслась: поэтому
  // прячем при прилипании, а возвращаем, только когда прокрутили заметно выше.
  const HINT_RETURN_GAP = 120;
  syncHint = () => {
    const stuck = textHead.classList.contains("text-head--stuck");
    const offset = headSentinel.getBoundingClientRect().top - root.getBoundingClientRect().top - parseFloat(getComputedStyle(player.el.parentElement).paddingTop) - player.el.offsetHeight;
    if (!stuck && offset < 0) textHead.classList.add("text-head--stuck");
    else if (stuck && offset > HINT_RETURN_GAP) textHead.classList.remove("text-head--stuck");
  };
  root.addEventListener("scroll", syncHint, { passive: true });
  syncHint();

  return {
    update() {},
    /** Новая версия этой же готовой записи: пересобираем текст на месте. `false` — нужен новый экран. */
    replace(record) {
      if (record?.meta.id !== meta.id || record.meta.status !== "done" || !record.transcript) return false;
      build(record);
      return true;
    },
    destroy() {
      document.removeEventListener("keydown", onKeydown);
      root.removeEventListener("scroll", syncToTop);
      root.removeEventListener("scroll", syncHint);
      root.removeEventListener("wheel", userScroll);
      root.removeEventListener("touchmove", userScroll);
      root.removeEventListener("keydown", onUserKey);
      root.removeEventListener("pointerdown", onUserPointer);
      ask.destroy();
      selectionAsk.destroy();
      playerObserver?.disconnect();
      sizeObserver?.disconnect();
      root.style.removeProperty("--player-h");
      search.destroy();
      player.destroy();
    },
  };
}
