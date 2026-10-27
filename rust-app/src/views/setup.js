// Экран первого запуска: что нужно скачать, сколько это весит и ход скачивания.

import { dropdown } from "../controls.js";
import { h, clear, formatBytes } from "../ui.js";
import { icon } from "../icons.js";
import { get } from "../state.js";
import { actions } from "../actions.js";
import { T } from "../strings.js";
import { seregaGentle } from "../../../serega/serega-gentle/assets/waapi/serega-gentle.js";
import "../../../serega/serega-gentle/assets/waapi/serega-gentle.css";

const ICON = { whisper: "musical-note", cuda: "microchip", diarize: "person", search: "magnifying-glass", llama: "chat-bubbles", llm: "sparkles" };

const choiceKey = (choice) => JSON.stringify(choice);
/** Вид компонента: `whisper` для `whisper:small`. */
const kind = (id) => id.split(":")[0];

/** Сколько можно не получать данных, прежде чем сказать об этом на экране. */
const STALL_MS = 10_000;

export function mountSetup(root) {
  let selected = new Set();
  let initialised = false;
  let animation;
  let actionsSignature = "";
  /** Обязательная модель Whisper при прошлой отрисовке: при смене выбора новая отмечается сама. */
  let lastRequired = null;
  const rows = new Map();

  const subtitle = h("p.muted", null, T.setup.subtitle);
  const title = h("h1.t-title-32", null, T.setup.title);
  const list = h("div.setup-list");
  const summary = h("span.t-subtitle.muted");
  const actionsBox = h("div.setup-actions");
  const note = h("div.setup-note.t-subtitle");

  clear(root).append(
    h("div.page", null,
      h("div.hero", null, title, subtitle),
      note,
      list,
      h("div.setup-footer", null, summary, actionsBox),
    ),
  );
  animation = seregaGentle(title, { phrases: [T.setup.title] });

  function progressOf(id) {
    return get().setupProgress[id];
  }

  function rowProgressText(c, p) {
    if (!p) return "";
    if (p.state === "retry" && p.retry) {
      return T.setup.retrying(p.retry.attempt, p.retry.attempts, p.retry.wait_s);
    }
    if (p.state === "progress" && c.measurable && p.at && Date.now() - p.at > STALL_MS) {
      return T.setup.stalled(Math.round((Date.now() - p.at) / 1000));
    }
    if (p.state === "error") {
      const text = p.error ?? T.setup.downloadFailed;
      // Остаток файла сохраняется: после сбоя связи скачивание идёт дальше, а не заново.
      return /места на диске/.test(text) ? text : `${text} ${T.setup.resume}`;
    }
    if (p.state === "cancelled") return T.setup.cancelled;
    if (!c.measurable) return T.setup.downloading;
    const percent = p.total ? Math.min(100, Math.floor((p.done / p.total) * 100)) : 0;
    return T.setup.progress(formatBytes(p.done), formatBytes(p.total), percent);
  }

  function buildRow(c, status) {
    const installing = status.installing;
    const checked = selected.has(c.id);
    const box = h("input", {
      type: "checkbox",
      className: "check",
      checked,
      disabled: c.installed || installing,
      "aria-label": c.title,
      onchange: (e) => {
        if (e.target.checked) selected.add(c.id);
        else selected.delete(c.id);
        patch();
      },
    });

    const right = c.installed
      ? h("span.chip.chip--green", null, icon("check", 16), T.setup.installed)
      : h("span.chip", null, c.size ? formatBytes(c.size) : T.setup.present);

    const bar = h("div.progress", null, h("div.progress__bar"));
    const text = h("div.t-subtitle.muted.setup-row__progress");
    const extra = [];

    if (c.id === "llm" && !c.installed && status.llm_options.length > 1) {
      const current = choiceKey(get().settings?.llm);
      extra.push(
        dropdown({
          className: "setup-row__select",
          disabled: installing,
          label: T.setup.llmChoice,
          value: current,
          options: status.llm_options.map((o) => [choiceKey(o.choice), T.setup.llmOption(o.title, o.available ? T.setup.llmHave : formatBytes(o.size))]),
          onChange: (key) => actions.chooseLlm(status.llm_options.find((o) => choiceKey(o.choice) === key).choice),
        }),
      );
    }

    // Другую модель Whisper можно сразу сделать основной: иначе пользователь качает large,
    // а расшифровка по-прежнему ждёт выбранную small.
    if (kind(c.id) === "whisper" && !c.required) {
      extra.push(
        h("button.btn.btn--small.setup-row__use", {
          type: "button",
          disabled: installing,
          onclick: (e) => {
            e.preventDefault();
            actions.chooseWhisper(c.id.split(":")[1]);
          },
        }, T.setup.useModel),
      );
    }

    const el = h("label.setup-row" + (c.installed ? ".setup-row--done" : ""), null,
      box,
      h("span.setup-row__icon", null, icon(c.installed ? "check-circle" : ICON[kind(c.id)] ?? "file", 20)),
      h("span.setup-row__body", null,
        h("span.setup-row__title", null, c.title, c.required && !c.installed && h("span.chip.chip--blue", null, T.setup.required)),
        h("span.t-subtitle.muted", null, c.description),
        ...extra,
        bar,
        text,
      ),
      right,
    );
    rows.set(c.id, { el, bar, text, box, c });
    return el;
  }

  function render() {
    const status = get().setup;
    if (!status) return;
    if (!initialised) {
      // Другие модели Whisper предлагаются, но не отмечаются: они весят гигабайты и нужны не всем.
      selected = new Set(status.components.filter((c) => !c.installed && (c.required || kind(c.id) !== "whisper")).map((c) => c.id));
      initialised = true;
    }
    const required = status.components.find((c) => c.required)?.id ?? null;
    if (lastRequired && required !== lastRequired && required) {
      selected.add(required);
      selected.delete(lastRequired);
    }
    lastRequired = required;
    rows.clear();
    clear(list).append(...status.components.map((c) => buildRow(c, status)));
    note.replaceChildren();
    if (!status.ffmpeg_found) {
      note.append(
        h("div.setup-warn", null, icon("exclamation", 20),
          h("span", null, T.setup.noFfmpeg)),
      );
    }
    patch();
  }

  function patch() {
    const status = get().setup;
    if (!status) return;
    let bytes = 0;
    let count = 0;
    for (const { c, bar, text, el, box } of rows.values()) {
      const p = progressOf(c.id);
      const active = p && (p.state === "start" || p.state === "progress" || p.state === "retry");
      const fill = bar.firstElementChild;
      bar.hidden = !active;
      bar.classList.toggle("progress--indeterminate", Boolean(active && (!c.measurable || !p.total)));
      if (active && c.measurable && p.total) fill.style.width = `${Math.min(100, (p.done / p.total) * 100)}%`;
      text.textContent = c.installed ? "" : rowProgressText(c, p);
      text.classList.toggle("setup-row__progress--error", p?.state === "error");
      text.classList.toggle("setup-row__progress--warn", p?.state === "retry" || (p?.state === "progress" && Boolean(p.at) && Date.now() - p.at > STALL_MS));
      el.classList.toggle("setup-row--active", Boolean(active));
      // У установленного галочка не нужна: иначе он выглядит отмеченным для скачивания.
      box.checked = !c.installed && (selected.has(c.id) || Boolean(active));
      if (!c.installed && selected.has(c.id)) {
        bytes += c.size;
        count += 1;
      }
    }

    const requiredMissing = status.components.some((c) => c.required && !c.installed);
    // Обязательную модель сняли: скачивание остального не поможет расшифровывать записи.
    const requiredUnmarked = status.components.some((c) => c.required && !c.installed && !selected.has(c.id));
    summary.textContent = status.installing
      ? T.setup.installing
      : count
        ? T.setup.selected(count, formatBytes(bytes)) + (requiredUnmarked ? ` · ${T.setup.needRequired}` : "")
        : requiredMissing
          ? T.setup.needRequired
          : T.setup.allInstalled;
    summary.classList.toggle("setup-summary--warn", !status.installing && requiredUnmarked);

    // Кнопки пересоздаются только когда меняется их набор: patch() вызывается при каждом событии
    // хода (скачивание, обработка записей), и щелчок между нажатием и отпусканием терялся бы,
    // а фокус с клавиатуры слетал бы с кнопки «Остановить».
    const signature = JSON.stringify([status.installing, count > 0, requiredMissing]);
    if (signature === actionsSignature) return;
    actionsSignature = signature;
    clear(actionsBox);
    if (status.installing) {
      actionsBox.append(h("button.btn", { type: "button", onclick: actions.setupCancel }, T.setup.stop));
    } else {
      if (count) {
        actionsBox.append(h("button.btn.btn--primary", { type: "button", onclick: () => actions.setupInstall([...selected]) }, icon("download", 18), T.setup.download));
      }
      actionsBox.append(
        requiredMissing
          ? h("button.btn", { type: "button", onclick: actions.home }, T.setup.skip)
          : h("button.btn" + (count ? "" : ".btn--primary"), { type: "button", onclick: actions.home }, count ? T.setup.later : T.setup.done),
      );
    }
  }

  render();
  actions.setupRefresh();
  // Раз в пару секунд пересчитываем подпись: «данные не приходят уже N с» меняется сама по себе.
  const stallTimer = setInterval(patch, 2000);

  return {
    update(keys = []) {
      if (keys.includes("setup")) render();
      else patch();
    },
    destroy() {
      clearInterval(stallTimer);
      animation?.destroy();
    },
  };
}
