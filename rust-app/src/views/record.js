// Карточка записи: текст по говорящим, плеер и вопросы с отрезками.

import { h, clear, formatTime, formatDate, formatDuration, speakerColor, speakerName } from "../ui.js";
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
  return h(
    "div.empty" + (failed ? ".empty--error" : ""),
    null,
    h("span.empty__icon", null, icon(failed ? "exclamation" : "pause", 26)),
    h("h2.t-title-20", null, failed ? "Не удалось расшифровать" : "Обработку прервали"),
    h("p", null, failed ? meta.error ?? "Причина неизвестна." : "Запись не успела обработаться. Можно запустить её ещё раз."),
    h("div.empty__actions", null,
      h("button.btn.btn--primary", { type: "button", onclick: () => actions.retry(meta.id) }, icon("arrow-rotate", 18), "Повторить"),
      h("button.btn.btn--danger", { type: "button", onclick: () => actions.remove(meta.id) }, icon("bin", 18), "Удалить запись"),
    ),
  );
}

/** Определение говорящих включено в настройках (до загрузки настроек считаем, что включено). */
const diarizeOn = () => get().settings?.diarize ?? true;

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
      h("h1.t-title-24.record-title", null, meta.name),
      h("div.record-head__meta.t-subtitle", null, chips),
    ),
    h("div.record-head__actions", null,
      done && meta.speakers == null && diarizeOn() &&
        h("button.btn", { type: "button", title: "Запись обработается заново, расшифровка займёт столько же времени", onclick: () => actions.retry(meta.id) }, icon("person", 18), "Определить говорящих"),
      done && h("button.btn", { type: "button", onclick: () => actions.copyText(meta.id) }, icon("copy", 18), "Копировать текст"),
      h("button.btn.btn--icon", { type: "button", "aria-label": "Удалить запись", title: "Удалить запись", onclick: () => actions.remove(meta.id) }, icon("bin", 20)),
    ),
  );
}

function askPanel(meta, player) {
  const log = h("div.ask__log");
  const input = h("input.field", { type: "text", placeholder: "Например: что решили по бюджету?", autocomplete: "off", "aria-label": "Вопрос по записи" });
  const send = h("button.btn.btn--primary.btn--send", { type: "submit", "aria-label": "Задать вопрос" }, icon("arrow-up", 20));
  let busy = false;

  const bubble = (msg) => {
    if (msg.role === "user") return h("div.bubble.bubble--user", null, msg.text);
    return h(
      "div.bubble.bubble--bot",
      null,
      h("div", null, msg.text),
      msg.hits?.length
        ? h("div.hits", null,
            h("div.hits__title.t-caption", null, msg.general ? "Основные моменты" : "Где это звучит"),
            msg.hits.map((hit) =>
              h("div.hit", { style: hit.speaker != null ? speakerStyle(hit.speaker) : "" },
                h("button.hit__main", { type: "button", onclick: () => player.playFrom(hit.start_ms), title: "Прослушать" },
                  h("span.hit__time.t-subtitle", null, formatTime(hit.start_ms)),
                  h("span.hit__text.t-subtitle", null, hit.text),
                ),
                h("button.btn.btn--icon.btn--tiny", { type: "button", "aria-label": "Вырезать отрезок", title: "Вырезать в mp3", onclick: () => actions.clip(meta.id, hit.start_ms, hit.end_ms) }, icon("scissors", 16)),
              ),
            ),
          )
        : null,
      msg.note && h("div.bubble__note.t-subtitle", null, msg.note),
    );
  };

  const empty = () =>
    h("div.ask__empty", null,
      h("p", null, "Спросите о конкретном («Что говорили про сроки?») или обо всей записи («О чём она?», «Какие решения приняли?»). В ответе будут отрезки, которые можно прослушать."),
    );

  function paint() {
    clear(log);
    const messages = get().chats[meta.id] ?? [];
    if (!messages.length && !busy) log.append(empty());
    else log.append(...messages.map(bubble));
    if (busy) log.append(h("div.bubble.bubble--bot.bubble--typing", { "aria-label": "Ищу ответ" }, h("i"), h("i"), h("i")));
    log.scrollTop = log.scrollHeight;
  }

  async function submit(question) {
    question = question.trim();
    if (!question || busy) return;
    input.value = "";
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
      reply = { role: "bot", text: String(e?.message ?? e), hits: [] };
    }
    busy = false;
    send.disabled = false;
    const now = get().chats;
    set({ chats: { ...now, [meta.id]: [...(now[meta.id] ?? []), reply] } });
    paint();
  }

  const form = h("form.ask__form", { onsubmit: (e) => { e.preventDefault(); submit(input.value); } }, input, send);
  paint();
  return h("aside.panel.panel--sticky", null, h("div.ask", null, h("h2.t-title-20", null, "Вопросы по записи"), log, form));
}

export function mountRecord(root) {
  const state = get();
  const { current } = state;
  clear(root);

  if (!current) {
    root.append(h("div.page", null, h("p.muted", null, "Загружаю запись…")));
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

  // Показываем целые предложения с диапазоном времени, а не обрывки сегментов whisper.
  const sentences = groupSentences(segments);
  const rows = sentences.map((seg) =>
    h("button.seg", { type: "button", style: seg.speaker != null ? speakerStyle(seg.speaker) : "", onclick: () => player.playFrom(seg.start_ms) },
      h("span.seg__time.t-subtitle", null, `${formatTime(seg.start_ms)}–${formatTime(seg.end_ms)}`),
      h("span", null,
        seg.speaker != null && h("span.seg__who.t-subtitle", null, speakerName(seg.speaker)),
        h("span.seg__text", null, seg.text),
      ),
    ),
  );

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

  audioUrl(meta.id).then((src) => src && player.setSource(src)).catch((e) => notify(e?.message ?? e));

  const extra = speakerIds.length ? [h("span.chip", null, icon("person", 14), `Говорящих: ${speakerIds.length}`)] : [];

  root.append(
    h("div.page.page--wide", null,
      header(meta, extra),
      player.el,
      h("div.split", null,
        h("section.panel", null,
          h("div.section-title", null, h("h2.t-title-20", null, "Текст")),
          speakerIds.length
            ? h("div.speakers", null, speakerIds.map((n) => h("span.speaker-tag.t-subtitle", { style: speakerStyle(n) }, speakerName(n))))
            : null,
          h("div.transcript", null, rows),
        ),
        askPanel(meta, player),
      ),
    ),
  );

  return { update() {}, destroy: () => player.destroy() };
}
