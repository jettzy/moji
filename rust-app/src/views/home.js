// Главный экран: приветствие, зона загрузки и очередь обработки.

import { h, clear, STAGE_TEXT, DEVICE_TEXT, STATUS_TEXT } from "../ui.js";
import { icon } from "../icons.js";
import { get } from "../state.js";
import { actions } from "../actions.js";
import { seregaGentle } from "../../../serega/serega-gentle/assets/waapi/serega-gentle.js";
import "../../../serega/serega-gentle/assets/waapi/serega-gentle.css";

const STAGES = ["decoding", "transcribing", "diarizing", "saving"];

function stepper(progress) {
  const index = progress ? STAGES.indexOf(progress.stage) : -1;
  return h(
    "div.steps",
    null,
    STAGES.map((stage, i) => {
      const cls = i < index ? "step--done" : i === index ? "step--active" : "";
      const width = i === index && progress.percent != null ? `${progress.percent}%` : "";
      const bar = h("i");
      if (width) bar.style.width = width;
      return h(`div.step.t-subtitle${cls ? "." + cls : ""}`, null, h("div.step__bar", null, bar), STAGE_TEXT[stage]);
    }),
  );
}

export function queueLine(meta, progress) {
  if (meta.status !== "processing") return "Ждёт своей очереди";
  if (!progress) return "Запускаю";
  return `${STAGE_TEXT[progress.stage]}${progress.percent != null ? ` · ${progress.percent}%` : ""}`;
}

/** Структура карточки: при её смене карточка собирается заново, иначе меняется только ход обработки. */
export function queueSignature(meta, progress) {
  return `${meta.id}|${meta.status}|${progress?.stage ?? ""}|${progress?.device ?? ""}`;
}

/** Правит текст и полосу этапа на месте, не пересоздавая кнопки. */
export function patchQueueCard(card, meta, progress) {
  const line = card.querySelector(".q-line");
  const text = queueLine(meta, progress);
  if (line && line.textContent !== text) line.textContent = text;
  const bar = card.querySelector(".step--active .step__bar > i");
  if (bar && progress?.percent != null) bar.style.width = `${progress.percent}%`;
}

export function queueCard(meta, progress) {
  const processing = meta.status === "processing";
  const device = progress?.device ? DEVICE_TEXT[progress.device] : null;
  return h(
    "div.card.card--queue",
    { "data-id": meta.id, "data-sig": queueSignature(meta, progress) },
    h(
      "div.card__row",
      null,
      h("div", null,
        h("div.ellipsis.strong", { title: meta.name }, meta.name),
        h("div.t-subtitle.muted.q-line", null, queueLine(meta, progress)),
      ),
      h("div.card__row", null,
        device && h("span.chip.chip--blue", null, icon("microchip", 14), device),
        !processing && h("span.chip", null, STATUS_TEXT.queued),
        h("button.btn.btn--small", { type: "button", onclick: () => actions.cancel(meta.id) }, "Отменить"),
      ),
    ),
    processing ? stepper(progress) : null,
  );
}

/** Рисует экран один раз; возвращает `update` для очереди, чтобы приветствие не проигрывалось заново. */
export function mountHome(root) {
  const title = h("h1.t-title-32", null, "Загрузите запись");
  const drop = h(
    "button.drop",
    { type: "button", onclick: actions.pickAndUpload },
    h("span.drop__icon", null, icon("cloud-up", 32)),
    h("span.t-title-20", null, "Перетащите файл сюда"),
    h("span.muted", null, "или выберите его на компьютере"),
    h("span.t-caption.muted", null, "mp3, wav, m4a, aac, ogg, flac, mp4"),
  );
  for (const type of ["dragover", "dragenter"]) {
    drop.addEventListener(type, (e) => {
      e.preventDefault();
      drop.classList.add("drop--over");
    });
  }
  for (const type of ["dragleave", "drop"]) drop.addEventListener(type, () => drop.classList.remove("drop--over"));
  drop.addEventListener("drop", (e) => {
    e.preventDefault();
    // В браузере (заглушка) путём служит имя файла; в Tauri пути приходят событием tauri://drag-drop.
    const file = e.dataTransfer?.files?.[0];
    if (file) actions.upload(file.name);
  });

  const queueBox = h("div");
  clear(root).append(
    h("div.page", null,
      h("div.hero", null, title, h("p.muted", null, "Расшифровка идёт на вашем компьютере. Файл никуда не отправляется.")),
      drop,
      queueBox,
    ),
  );

  const animation = seregaGentle(title, { phrases: ["Загрузите запись"] });

  function update() {
    const { records, progress } = get();
    const queue = records.filter((r) => r.status === "processing" || r.status === "queued");
    const cards = [...queueBox.querySelectorAll(".card--queue")];
    if (queue.length && cards.length === queue.length && queue.every((m, i) => cards[i].dataset.sig === queueSignature(m, progress[m.id]))) {
      queue.forEach((m, i) => patchQueueCard(cards[i], m, progress[m.id]));
      return;
    }
    clear(queueBox);
    if (!queue.length) return;
    queueBox.append(
      h("div.section-title", null, h("h2.t-title-20", null, "Обработка"), h("span.t-subtitle.muted", null, `${queue.length} в очереди`)),
      h("div.cards", null, queue.map((m) => queueCard(m, progress[m.id]))),
    );
  }
  update();
  return { update, destroy: () => animation.destroy() };
}
