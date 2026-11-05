// Главный экран: приветствие, зона загрузки и очередь обработки.

import { h, clear, formatBytes } from "../ui.js";
import { T } from "../strings.js";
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
      const track = h("div.step__bar", i === index ? { role: "progressbar", "aria-label": T.stage[stage], "aria-valuemin": 0, "aria-valuemax": 100, "aria-valuenow": progress.percent ?? null } : null, bar);
      return h(`div.step.t-subtitle${cls ? "." + cls : ""}`, null, track, T.stage[stage]);
    }),
  );
}

export function queueLine(meta, progress) {
  if (meta.status !== "processing") return T.home.waiting;
  if (!progress) return T.home.starting;
  // whisper сообщает проценты только после первых 30 секунд звука: на процессоре это минуты тишины.
  if (progress.stage === "transcribing" && !progress.percent) return `${T.stage.transcribing} · ${T.home.slowStart}`;
  return `${T.stage[progress.stage]}${progress.percent != null ? ` · ${progress.percent}%` : ""}`;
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
  if (bar && progress?.percent != null) {
    bar.style.width = `${progress.percent}%`;
    bar.parentElement.setAttribute("aria-valuenow", progress.percent);
  }
}

export function queueCard(meta, progress) {
  const processing = meta.status === "processing";
  const device = progress?.device ? T.device[progress.device] : null;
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
        device && h("span.chip.chip--blue", null, icon("microchip", 16), device),
        h("button.btn.btn--small", { type: "button", onclick: () => actions.cancel(meta.id) }, processing ? T.queue.stop : T.queue.remove),
      ),
    ),
    processing ? stepper(progress) : null,
  );
}

/** Рисует экран один раз; возвращает `update` для очереди, чтобы приветствие не проигрывалось заново. */
export function mountHome(root) {
  const title = h("h1.t-title-32", null, T.home.title);
  const drop = h(
    "button.drop",
    { type: "button", onclick: actions.pickAndUpload },
    h("span.drop__icon", null, icon("cloud-up", 24)),
    h("span.t-title-20", null, T.home.dropMain),
    h("span.muted", null, T.home.dropHint),
    h("span.t-caption.muted", null, T.home.formats),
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
    const names = [...(e.dataTransfer?.files ?? [])].map((f) => f.name);
    if (names.length) actions.uploadMany(names);
  });

  const queueBox = h("div");
  const modelBox = h("div");
  clear(root).append(
    h("div.page", null,
      h("div.hero", null, title, h("p.muted", null, T.home.privacy)),
      modelBox,
      drop,
      queueBox,
    ),
  );

  const animation = seregaGentle(title, { phrases: [T.home.title] });

  /**
   * Выбранная модель Whisper не скачана: записи примутся, но упадут с ошибкой. Предупреждаем
   * до загрузки и даём скачать модель здесь же. Кнопка пересоздаётся, только когда меняется состояние.
   */
  let modelSignature = "";
  function updateModel() {
    const { setup, setupProgress } = get();
    const c = setup?.components.find((x) => x.required && !x.installed && x.id.startsWith("whisper:"));
    const p = c && setupProgress[c.id];
    const busy = Boolean(setup?.installing);
    const signature = c ? JSON.stringify([c.id, busy, p?.state ?? null]) : "";
    const text = () => {
      if (p?.state === "error") return p.error ?? T.setup.downloadFailed;
      if (busy && p?.total) return T.home.modelDownloading(Math.min(100, Math.floor((p.done / p.total) * 100)));
      return T.home.modelMissing(c.id.split(":")[1]);
    };
    if (signature === modelSignature) {
      const line = modelBox.querySelector(".model-warn__text");
      if (line && c) line.textContent = text();
      return;
    }
    modelSignature = signature;
    clear(modelBox);
    if (!c) return;
    modelBox.append(
      h("div.setup-warn.model-warn", { role: "status" },
        icon("exclamation", 20),
        h("span.model-warn__text", null, text()),
        busy
          ? null
          : h("button.btn.btn--small.btn--primary", { type: "button", onclick: () => actions.setupInstall([c.id]) },
              icon("download", 16), T.home.modelDownload(formatBytes(c.size))),
      ),
    );
  }

  function update() {
    updateModel();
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
      h("div.section-title", null, h("h2.t-title-20", null, T.home.queueTitle), h("span.t-subtitle.muted", null, T.home.queueCount(queue.length))),
      h("div.cards", null, queue.map((m) => queueCard(m, progress[m.id]))),
    );
  }
  update();
  return { update, destroy: () => animation.destroy() };
}
