// Плеер записи. Когда у записи есть адрес звука (I5), играет <audio>.
// Пока адреса нет (заглушка в браузере), ход воспроизведения имитируется таймером.

import { h, formatTime } from "../ui.js";
import { icon } from "../icons.js";
import { T } from "../strings.js";
import { dropdown } from "../controls.js";

const RATES = [0.75, 1, 1.25, 1.5, 2];
const RATE_KEY = "playbackRate";
const BACK_SECONDS = 10;
const FORWARD_SECONDS = 15;

function savedRate() {
  try {
    const rate = Number(localStorage.getItem(RATE_KEY));
    return RATES.includes(rate) ? rate : 1;
  } catch {
    return 1;
  }
}

/** `onError(message)` — звук записи не открылся. */
export function createPlayer({ durationMs, waitForSource = false, onTime, onError }) {
  let audio = null;
  let failed = false;
  let playing = false;
  let position = 0;
  let last = 0;
  let raf = 0;
  let rate = savedRate();

  const fill = h("div.range__fill");
  const thumb = h("div.range__thumb");
  const current = h("span.t-subtitle.player__time", null, "0:00");
  const total = h("span.t-subtitle.player__time", null, formatTime(durationMs));
  const playIcon = h("span.icon");
  const button = h("button.player__play", { type: "button", onclick: toggle, "aria-label": T.record.play }, playIcon);
  const back = skipButton("back", "rotate-ccw", T.record.skipBack(BACK_SECONDS), -BACK_SECONDS);
  const forward = skipButton("forward", "arrow-rotate", T.record.skipForward(FORWARD_SECONDS), FORWARD_SECONDS);
  const range = h("div.range", { onpointerdown: onPointer, role: "slider", tabIndex: 0, "aria-label": T.record.position, "aria-valuemin": 0, "aria-valuemax": Math.round(durationMs / 1000), "aria-valuenow": 0 }, h("div.range__track", null, fill), thumb);
  range.addEventListener("keydown", (e) => {
    if (failed) return;
    if (e.key === "ArrowLeft") seek(position - 5000);
    if (e.key === "ArrowRight") seek(position + 5000);
  });
  const speed = dropdown({
    className: "dropdown--sm player__speed",
    label: T.record.speed,
    options: RATES.map((r) => [String(r), T.record.speedOption(r)]),
    value: String(rate),
    onChange: (value) => setRate(Number(value)),
  });
  const el = h("div.player", null, h("div.player__controls", null, back, button, forward), current, range, total, speed);
  setIcon();
  updateSkipButtons();

  function skipButton(direction, glyph, label, seconds) {
    return h(`button.btn.btn--icon.player__skip.player__${direction}`, {
      type: "button", title: label, "aria-label": label,
      onclick: () => seek((audio ? audio.currentTime * 1000 : position) + seconds * 1000),
    }, icon(glyph, 24));
  }

  function setIcon() {
    playIcon.replaceChildren(icon(playing ? "pause" : "play", 24));
    button.setAttribute("aria-label", playing ? T.record.pause : T.record.play);
  }

  function updateSkipButtons() {
    const unavailable = failed || (audio
      ? audio.readyState < audio.HAVE_METADATA || !Number.isFinite(audio.duration)
      : waitForSource);
    back.disabled = unavailable || !(position > 0);
    forward.disabled = unavailable || !(position < durationMs);
  }

  function render() {
    const ratio = durationMs ? Math.min(position / durationMs, 1) : 0;
    fill.style.width = `${ratio * 100}%`;
    thumb.style.left = `${ratio * 100}%`;
    current.textContent = formatTime(position);
    range.setAttribute("aria-valuenow", Math.round(position / 1000));
    updateSkipButtons();
    onTime?.(position);
  }

  function frame(now) {
    if (!playing) return;
    if (audio) position = audio.currentTime * 1000;
    else {
      position += (now - last) * rate;
      last = now;
    }
    if (position >= durationMs) {
      position = durationMs;
      pause();
    }
    render();
    if (playing) raf = requestAnimationFrame(frame);
  }

  /** Ход по кадрам; `<audio>` при этом уже играет или играть некому (заглушка). */
  function start() {
    playing = true;
    last = performance.now();
    setIcon();
    cancelAnimationFrame(raf);
    raf = requestAnimationFrame(frame);
  }

  function stop() {
    playing = false;
    cancelAnimationFrame(raf);
    setIcon();
  }

  function play() {
    if (failed) return;
    if (position >= durationMs) position = 0;
    start();
    // AbortError — игру прервали паузой или сменой позиции, это не поломка звука.
    audio?.play().catch((e) => (e?.name === "AbortError" ? stop() : fail()));
  }

  function pause() {
    stop();
    audio?.pause();
  }

  /** Звук не открылся: плеер блокируется и говорит об этом, а не «играет» молча по таймеру. */
  function fail(message = T.record.audioFailed) {
    if (failed) return;
    failed = true;
    pause();
    audio = null;
    button.disabled = true;
    updateSkipButtons();
    button.title = message;
    range.setAttribute("aria-disabled", "true");
    el.classList.add("player--failed");
    onError?.(message);
  }

  function setRate(next) {
    rate = next;
    if (audio) audio.playbackRate = rate;
    try {
      localStorage.setItem(RATE_KEY, String(rate));
    } catch {
      // Хранилище недоступно: скорость действует до закрытия окна.
    }
  }

  function toggle() {
    if (playing) pause();
    else play();
  }

  function seek(ms) {
    position = Math.min(Math.max(ms, 0), durationMs);
    if (audio) audio.currentTime = position / 1000;
    render();
  }

  function onPointer(e) {
    if (failed) return;
    const rect = range.getBoundingClientRect();
    const move = (ev) => seek(((ev.clientX - rect.left) / rect.width) * durationMs);
    move(e);
    range.setPointerCapture(e.pointerId);
    range.addEventListener("pointermove", move);
    range.addEventListener("pointerup", () => range.removeEventListener("pointermove", move), { once: true });
  }

  return {
    el,
    seek,
    /** Текущая позиция, мс. */
    time: () => position,
    /** Перейти к моменту и сразу играть. */
    playFrom(ms) {
      seek(ms);
      if (!playing) play();
    },
    /**
     * Подключает звук. Если игра уже шла по таймеру, она продолжится со звуком. Пауза, игра и конец
     * файла берутся у самого `<audio>`: их меняют и медиаклавиши Windows, и файл короче `duration_sec`.
     */
    setSource(src) {
      const was = playing;
      pause();
      const a = new Audio(src);
      audio = a;
      a.playbackRate = rate;
      updateSkipButtons();
      const mine = (fn) => () => {
        if (audio === a) fn();
      };
      a.addEventListener("error", mine(() => fail()));
      let metadataLoaded = false;
      function syncDuration() {
        if (Number.isFinite(a.duration)) {
          durationMs = a.duration * 1000;
          total.textContent = formatTime(durationMs);
          range.setAttribute("aria-valuemax", Math.round(durationMs / 1000));
        }
      }
      // Позицию до загрузки данных браузер может не принять: ставим её, когда длительность известна.
      a.addEventListener("loadedmetadata", mine(() => {
        metadataLoaded = true;
        syncDuration();
        seek(position);
      }));
      a.addEventListener("durationchange", mine(() => {
        if (!metadataLoaded) return;
        syncDuration();
        position = Math.min(a.currentTime * 1000, durationMs);
        render();
      }));
      a.addEventListener("play", mine(() => { if (!playing) start(); }));
      a.addEventListener("pause", mine(() => { if (playing) stop(); }));
      a.addEventListener("ended", mine(() => {
        stop();
        position = durationMs;
        render();
      }));
      a.currentTime = position / 1000;
      if (was) play();
    },
    /** Звук не открылся (например, не нашёлся файл записи). */
    fail,
    destroy() {
      pause();
      audio?.removeAttribute("src");
      audio = null;
    },
  };
}
