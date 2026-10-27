// Плеер записи. Когда у записи есть адрес звука (I5), играет <audio>.
// Пока адреса нет (заглушка в браузере), ход воспроизведения имитируется таймером.

import { h, formatTime } from "../ui.js";
import { icon } from "../icons.js";
import { T } from "../strings.js";
import { dropdown } from "../controls.js";

const RATES = [0.75, 1, 1.25, 1.5, 2];
const RATE_KEY = "playbackRate";

function savedRate() {
  try {
    const rate = Number(localStorage.getItem(RATE_KEY));
    return RATES.includes(rate) ? rate : 1;
  } catch {
    return 1;
  }
}

export function createPlayer({ durationMs, onTime }) {
  let audio = null;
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
  const range = h("div.range", { onpointerdown: onPointer, role: "slider", tabIndex: 0, "aria-label": T.record.position, "aria-valuemin": 0, "aria-valuemax": Math.round(durationMs / 1000) }, h("div.range__track", null, fill), thumb);
  range.addEventListener("keydown", (e) => {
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
  const el = h("div.player", null, button, current, range, total, speed);
  setIcon();

  function setIcon() {
    playIcon.replaceChildren(icon(playing ? "pause" : "play", 24));
    button.setAttribute("aria-label", playing ? T.record.pause : T.record.play);
  }

  function render() {
    const ratio = durationMs ? Math.min(position / durationMs, 1) : 0;
    fill.style.width = `${ratio * 100}%`;
    thumb.style.left = `${ratio * 100}%`;
    current.textContent = formatTime(position);
    range.setAttribute("aria-valuenow", Math.round(position / 1000));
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

  function play() {
    if (position >= durationMs) position = 0;
    playing = true;
    last = performance.now();
    audio?.play().catch(() => pause());
    setIcon();
    raf = requestAnimationFrame(frame);
  }

  function pause() {
    playing = false;
    audio?.pause();
    cancelAnimationFrame(raf);
    setIcon();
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
    /** Подключает звук. Если игра уже шла по таймеру, она продолжится со звуком. */
    setSource(src) {
      const was = playing;
      pause();
      audio = new Audio(src);
      audio.playbackRate = rate;
      audio.addEventListener("error", () => {
        audio = null;
      });
      audio.currentTime = position / 1000;
      if (was) play();
    },
    destroy() {
      pause();
      audio?.removeAttribute("src");
      audio = null;
    },
  };
}
