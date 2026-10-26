// Кот на логотипе: нажатие мурлычет и выпускает значки (волны, облачко диалога), частые нажатия добавляют их.
// Звук: две записи мурлыканья (CC0, Kerzoven, OpenGameArt), играют по кругу, пока кот гладится.
import BUBBLE from "./lucide/message-circle.svg?raw";
import WAVES from "./lucide/waves.svg?raw";
import SLEEPY from "./sounds/purr-sleepy.ogg";
import ACTIVE from "./sounds/purr-active.ogg";

const MAX_PUFFS = 24;
const COMBO_RESET_MS = 700;
const PURR_STEP_SEC = 0.9;
const PURR_MAX_SEC = 4;
const VOLUME = 0.16; // тихо, чтобы не раздражать

let ctx = null;
let loading = null;
let voice = null;
let purrUntil = 0;
let combo = 0;
let lastClick = -Infinity;
let alive = 0;

const reducedMotion = () => window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;

/** Читает и разбирает обе записи один раз; пока они грузятся, нажатия работают без звука. */
function loadSounds(ac) {
  loading ??= Promise.all(
    [SLEEPY, ACTIVE].map((url) =>
      fetch(url)
        .then((r) => r.arrayBuffer())
        .then((data) => ac.decodeAudioData(data)),
    ),
  ).then(([sleepy, active]) => ({ sleepy, active }));
  return loading;
}

function stopVoice(v, at) {
  v.gain.gain.cancelScheduledValues(at);
  v.gain.gain.setValueAtTime(v.gain.gain.value, at);
  v.gain.gain.linearRampToValueAtTime(0, at + 0.35);
  v.src.stop(at + 0.4);
}

/** Включает или продлевает мурлыканье: спокойная запись, при частых нажатиях — активная. */
async function purr(strength) {
  const AC = window.AudioContext || window.webkitAudioContext;
  if (!AC) return;
  try {
    ctx ??= new AC();
    if (ctx.state === "suspended") ctx.resume();
    const sounds = await loadSounds(ctx);
    const now = ctx.currentTime;
    const kind = strength >= 2 ? "active" : "sleepy";
    if (voice && voice.kind !== kind) {
      stopVoice(voice, now);
      voice = null;
    }
    let fresh = false;
    if (!voice || now > voice.end) {
      const src = ctx.createBufferSource();
      src.buffer = sounds[kind];
      src.loop = true;
      const gain = ctx.createGain();
      gain.gain.value = 0;
      src.connect(gain).connect(ctx.destination);
      src.start();
      voice = { src, gain, kind, end: 0 };
      fresh = true;
    }
    purrUntil = Math.min(Math.max(purrUntil, now) + PURR_STEP_SEC, now + PURR_MAX_SEC);
    voice.end = purrUntil + 0.5;
    const g = voice.gain.gain;
    g.cancelScheduledValues(now);
    g.setValueAtTime(fresh ? 0 : g.value, now);
    g.linearRampToValueAtTime(VOLUME, now + 0.15);
    g.setValueAtTime(VOLUME, purrUntil);
    g.linearRampToValueAtTime(0, purrUntil + 0.45);
    voice.src.stop(purrUntil + 0.5);
  } catch {
    // Звук недоступен (нет устройства вывода или файл не прочитался): значки всё равно работают.
  }
}

/** Один значок вылетает из кота, уходит вверх и в сторону и тает, расплываясь. Выбор значка и путь случайные. */
function puff(host, delay) {
  if (alive >= MAX_PUFFS) return;
  alive++;
  const bit = document.createElement("span");
  bit.className = "purr-bit";
  bit.setAttribute("aria-hidden", "true");
  bit.innerHTML = Math.random() < 0.5 ? BUBBLE : WAVES;
  const size = 14 + Math.random() * 6;
  bit.style.width = bit.style.height = `${size}px`;
  host.append(bit);
  // Вылетает из-за края кота: вправо, вверх или влево, вниз не бывает.
  const r = Math.random();
  const side = r < 0.4 ? 1 : r < 0.8 ? 0 : -1;
  const rnd = (min, max) => min + Math.random() * (max - min);
  const from = side === 0 ? [rnd(-8, 8), -14] : [side * 14, rnd(-8, 2)];
  const to = side === 0 ? [rnd(-14, 14), rnd(-34, -24)] : [side * rnd(34, side > 0 ? 64 : 40), rnd(-24, -4)];
  const turn = (Math.random() - 0.5) * 40;
  const at = (k) => {
    const x = from[0] + (to[0] - from[0]) * k;
    const y = from[1] + (to[1] - from[1]) * k;
    return `translate(calc(-50% + ${x}px), calc(-50% + ${y}px)) rotate(${turn * k}deg) scale(${0.6 + 0.5 * k})`;
  };
  let gone = false;
  const done = () => {
    if (gone) return;
    gone = true;
    bit.remove();
    alive--;
  };
  const anim = bit.animate(
    [
      { transform: at(0), opacity: 0, filter: "blur(2px)" },
      { transform: at(0.25), opacity: 0.9, filter: "blur(0)", offset: 0.2 },
      { transform: at(0.65), opacity: 0.7, filter: "blur(1px)", offset: 0.6 },
      { transform: at(1), opacity: 0, filter: "blur(6px)" },
    ],
    { duration: 1100 + Math.random() * 400, delay, easing: "cubic-bezier(.25,.6,.35,1)", fill: "both" },
  );
  anim.onfinish = anim.oncancel = done;
  // Если окно было в фоне и события анимации не пришли, значок всё равно уберётся.
  setTimeout(done, 1100 + 400 + delay + 500);
}

/** Кнопка-кот: `host` — элемент, внутри которого появляются значки. */
export function attachPurr(button, host = button) {
  button.addEventListener("click", () => {
    const now = performance.now();
    combo = now - lastClick < COMBO_RESET_MS ? combo + 1 : 0;
    lastClick = now;
    purr(combo);
    if (reducedMotion()) return;
    const count = 1 + Math.min(combo, 4);
    for (let i = 0; i < count; i++) puff(host, i * 80);
    button.animate(
      [{ transform: "scale(1)" }, { transform: "scale(.9)" }, { transform: "scale(1)" }],
      { duration: 220, easing: "ease-out" },
    );
  });
}
