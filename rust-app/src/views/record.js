// Карточка записи: текст по говорящим, плеер и вопросы с отрезками.

import { h, clear, formatTime, formatDate, formatDuration, speakerColor, speakerName, emptyState } from "../ui.js";
import { T } from "../strings.js";
import { contextMenu, menuButton } from "../controls.js";
import { createTextSearch } from "./textsearch.js";
import { icon } from "../icons.js";
import { get, set } from "../state.js";
import { api, audioUrl } from "../api.js";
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

function header(meta, extra) {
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
      done && meta.speakers == null && diarizeOn() &&
        h("button.btn", { type: "button", title: T.record.detectSpeakersHint, onclick: () => actions.retry(meta.id) }, icon("person", 18), T.record.detectSpeakers),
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
  const clearBtn = h("button.btn.btn--icon.btn--tiny", { type: "button", hidden: true, "aria-label": T.ask.clear, title: T.ask.clear, onclick: async () => { if (await actions.clearChat(meta.id)) paint(); } }, icon("bin", 16));
  const send = h("button.btn.btn--primary.btn--send", { type: "submit", "aria-label": T.ask.send, title: T.ask.send }, icon("arrow-up", 20));
  let busy = false;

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
  const statusBubble = () => {
    stageEl = h("span.t-subtitle.muted", null, T.ask.searching);
    hintEl = h("div.bubble__note.t-subtitle.bubble__hint", { hidden: true }, T.ask.longHint);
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
    clearBtn.hidden = !messages.length || busy;
    if (!messages.length && !busy) log.append(empty());
    else log.append(...messages.map(bubble));
    if (busy) log.append(statusBubble());
    const scroll = () => {
      const question = toAnswer ? [...log.querySelectorAll(".bubble--user")].at(-1) : null;
      if (question) log.scrollTop += question.getBoundingClientRect().top - log.getBoundingClientRect().top - 8;
      else log.scrollTop = log.scrollHeight;
    };
    scroll();
    // Высота пузыря ожидания устанавливается после раскладки: докручиваем ещё раз.
    requestAnimationFrame(scroll);
  }

  /** Номер текущего вопроса: ответ на остановленный вопрос отбрасывается. */
  let turn = 0;
  let pending = "";
  /** Когда началась первая часть длинной записи: по ней оценивается, сколько осталось. */
  let firstPartAt = 0;
  const onStage = (e) => {
    if (e.detail.id !== meta.id || !stageEl) return;
    const { stage, part } = e.detail;
    let text = T.ask.stage[stage] ?? T.ask.searching;
    if (part) {
      const [i, n] = part;
      const now = Date.now();
      if (i === 1) firstPartAt = now;
      text = T.ask.readingPart(i, n);
      if (i >= 2 && firstPartAt) {
        const left = Math.round(((now - firstPartAt) / (i - 1)) * (n - i + 1) / 60000);
        if (left >= 1) text += ` · ${T.ask.remaining(left)}`;
      }
      if (hintEl) hintEl.hidden = false;
    }
    stageEl.textContent = text;
  };

  /** Останавливает ответ: вопрос убирается из истории и возвращается в поле ввода. */
  function stop() {
    if (!busy) return;
    turn += 1;
    document.removeEventListener("ask-stage", onStage);
    api.cancelAsk(meta.id).catch(() => {});
    busy = false;
    send.disabled = false;
    const chats = get().chats;
    set({ chats: { ...chats, [meta.id]: (chats[meta.id] ?? []).slice(0, -1) } });
    input.value = pending;
    paint();
    input.focus();
    notify(T.ask.stopped);
  }

  async function submit(question) {
    question = question.trim();
    if (!question || busy) return;
    input.value = "";
    pending = question;
    firstPartAt = 0;
    const mine = ++turn;
    document.addEventListener("ask-stage", onStage);
    busy = true;
    send.disabled = true;
    const chats = get().chats;
    set({ chats: { ...chats, [meta.id]: [...(chats[meta.id] ?? []), { role: "user", text: question }] } });
    paint();
    let reply;
    try {
      const r = await api.ask(meta.id, question);
      reply = { role: "bot", text: r.text, hits: r.hits, note: r.llm_error, general: r.general };
    } catch (e) {
      reply = { role: "bot", text: String(e?.message ?? e), hits: [], error: true };
    }
    if (mine !== turn) return;
    document.removeEventListener("ask-stage", onStage);
    busy = false;
    send.disabled = false;
    const now = get().chats;
    set({ chats: { ...now, [meta.id]: [...(now[meta.id] ?? []), reply] } });
    paint({ toAnswer: true });
    actions.saveChat(meta.id);
  }

  const form = h("form.ask__form", { onsubmit: (e) => { e.preventDefault(); submit(input.value); } }, input, send);
  paint();
  actions.loadChat(meta.id).then(paint);
  return h("aside.panel.panel--sticky", null, h("div.ask", null, h("div.ask__head", null, h("h2.t-title-20", null, T.ask.title), clearBtn), log, form));
}

export function mountRecord(root) {
  const state = get();
  const { current } = state;
  clear(root);

  if (!current) {
    root.append(h("div.page", null, h("p.muted", null, T.record.loading)));
    return { update() {}, destroy() {} };
  }

  const { meta, transcript } = current;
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

  const segments = transcript.segments;
  const durationMs = Math.round((meta.duration_sec ?? 0) * 1000) || (segments.at(-1)?.end_ms ?? 0);
  const speakerIds = [...new Set(segments.map((s) => s.speaker).filter((s) => s != null))].sort((a, b) => a - b);

  // Имена говорящих правятся на месте: метки обновляются без перерисовки экрана и плеера.
  const names = [...(meta.speaker_names ?? [])];
  const labels = [];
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
        if (save) {
          const next = [...names];
          while (next.length <= n) next.push("");
          next[n] = input.value;
          const saved = await actions.renameSpeakers(meta.id, next);
          if (saved) names.splice(0, names.length, ...saved);
          refreshLabels();
        }
        input.replaceWith(tag);
      };
      input.addEventListener("keydown", (e) => {
        if (e.key === "Enter") finish(true);
        else if (e.key === "Escape") finish(false);
      });
      input.addEventListener("blur", () => finish(true));
      tag.replaceWith(input);
      input.focus();
      input.select();
    };
    return tag;
  }

  /** Пересчёт разметки говорящих: автоматически или с известным числом людей. */
  let redetecting = false;
  const redetectBtn = menuButton({
    button: h("button.btn.btn--small", { type: "button", title: T.record.redetectHint }, icon("arrow-rotate", 16), T.record.redetect),
    label: T.record.redetectMenu,
    items: () => [
      { key: "auto", label: T.record.redetectAuto, hint: T.record.redetectHint },
      ...[1, 2, 3, 4, 5, 6].map((k) => ({ key: String(k), label: T.record.redetectCount(k) })),
    ],
    onSelect: async (key) => {
      if (redetecting) return;
      redetecting = true;
      redetectBtn.disabled = true;
      redetectBtn.replaceChildren(icon("arrow-rotate", 16), T.record.redetecting);
      await actions.rediarize(meta.id, key === "auto" ? null : Number(key));
      // При успехе экран перерисуется с новой разметкой; при ошибке возвращаем кнопку.
      redetecting = false;
      redetectBtn.disabled = false;
      redetectBtn.replaceChildren(icon("arrow-rotate", 16), T.record.redetect);
    },
  });

  // Показываем целые предложения с диапазоном времени, а не обрывки сегментов whisper.
  const sentences = groupSentences(segments);
  const textEls = sentences.map((seg) => h("span.seg__text", null, seg.text));
  const rows = sentences.map((seg, i) => {
    const row = h("button.seg", { type: "button", style: seg.speaker != null ? speakerStyle(seg.speaker) : "", onclick: () => player.playFrom(seg.start_ms) },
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

  let activeIndex = -1;
  const player = createPlayer({
    durationMs,
    onTime(ms) {
      const i = sentences.findIndex((s) => ms >= s.start_ms && ms < s.end_ms);
      if (i === activeIndex) return;
      rows[activeIndex]?.classList.remove("seg--active");
      activeIndex = i;
      rows[i]?.classList.add("seg--active");
      rows[i]?.scrollIntoView({ block: "nearest", behavior: "smooth" });
    },
  });

  const transcriptEl = h("div.transcript", null, rows);
  const toTop = h("button.btn.btn--icon.to-top", { type: "button", hidden: true, "aria-label": T.record.toTop, title: T.record.toTop, onclick: () => scrollerOf().scrollTo({ top: 0, behavior: "smooth" }) }, icon("chevron-up", 20));
  /** Что прокручивается: список реплик в широком окне, вся страница в узком. */
  const scrollerOf = () => (getComputedStyle(transcriptEl).overflowY === "auto" ? transcriptEl : root);
  const syncToTop = () => {
    toTop.hidden = scrollerOf().scrollTop < 300;
  };
  transcriptEl.addEventListener("scroll", syncToTop);
  root.addEventListener("scroll", syncToTop);

  const search = createTextSearch({
    items: sentences.map((seg, i) => ({ el: textEls[i], text: seg.text })),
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

  audioUrl(meta.id).then((src) => src && player.setSource(src)).catch((e) => notify(e?.message ?? e));

  const extra = speakerIds.length ? [h("span.chip", null, icon("person", 16), T.record.speakersCount(speakerIds.length))] : [];

  root.append(
    h("div.page.page--wide", null,
      header(meta, extra),
      player.el,
      h("div.split", null,
        h("section.panel.panel--text", null,
          // Шапка остаётся на виду при прокрутке: в узком окне прокручивается вся страница.
          h("div.text-head", null,
            h("div.section-title.section-title--search", null, h("h2.t-title-20", null, T.record.textTitle), search.el),
            speakerIds.length ? h("div.speakers", null, speakerIds.map(speakerTag), redetectBtn) : null,
            speakerIds.length && !hintHidden() ? speakersHint() : null,
          ),
          transcriptEl,
          toTop,
        ),
        askPanel(meta, player),
      ),
    ),
  );

  return {
    update() {},
    destroy() {
      document.removeEventListener("keydown", onKeydown);
      root.removeEventListener("scroll", syncToTop);
      search.destroy();
      player.destroy();
    },
  };
}
