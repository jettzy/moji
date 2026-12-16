// Иконки Lucide (https://lucide.dev, лицензия ISC и MIT, см. lucide/LICENSE), подключаются как текст SVG и красятся через currentColor.
import arrowUp from "./lucide/arrow-up.svg?raw";
import arrowRotate from "./lucide/rotate-cw.svg?raw";
import rotateCcw from "./lucide/rotate-ccw.svg?raw";
import bin from "./lucide/trash-2.svg?raw";
import check from "./lucide/check.svg?raw";
import checkCircle from "./lucide/circle-check.svg?raw";
import chevronDown from "./lucide/chevron-down.svg?raw";
import chevronUp from "./lucide/chevron-up.svg?raw";
import chevronLeft from "./lucide/chevron-left.svg?raw";
import chatBubbles from "./lucide/messages-square.svg?raw";
import cloudUp from "./lucide/cloud-upload.svg?raw";
import copy from "./lucide/copy.svg?raw";
import download from "./lucide/download.svg?raw";
import exclamation from "./lucide/circle-alert.svg?raw";
import file from "./lucide/file.svg?raw";
import gear from "./lucide/settings.svg?raw";
import magnifyingGlass from "./lucide/search.svg?raw";
import microchip from "./lucide/cpu.svg?raw";
import minus from "./lucide/minus.svg?raw";
import musicalNote from "./lucide/music.svg?raw";
import pause from "./lucide/pause.svg?raw";
import person from "./lucide/user.svg?raw";
import play from "./lucide/play.svg?raw";
import pencil from "./lucide/pencil.svg?raw";
import plus from "./lucide/plus.svg?raw";
import scissors from "./lucide/scissors.svg?raw";
import sparkles from "./lucide/sparkles.svg?raw";
import square from "./lucide/square.svg?raw";
import x from "./lucide/x.svg?raw";

const ICONS = {
  "arrow-up": arrowUp,
  "arrow-rotate": arrowRotate,
  "rotate-ccw": rotateCcw,
  bin,
  check,
  "check-circle": checkCircle,
  "chevron-down": chevronDown,
  "chevron-up": chevronUp,
  "chevron-left": chevronLeft,
  "chat-bubbles": chatBubbles,
  "cloud-up": cloudUp,
  copy,
  download,
  exclamation,
  file,
  gear,
  "magnifying-glass": magnifyingGlass,
  microchip,
  minus,
  "musical-note": musicalNote,
  pause,
  person,
  play,
  pencil,
  plus,
  scissors,
  sparkles,
  square,
  x,
};

/** Элемент-иконка. Размер задаётся в пикселях, цвет берётся у родителя. */
export function icon(name, size = 20) {
  const span = document.createElement("span");
  span.className = "icon";
  span.innerHTML = ICONS[name] ?? "";
  const svg = span.firstElementChild;
  if (svg) {
    svg.classList.add("deslop-icon");
    svg.setAttribute("width", size);
    svg.setAttribute("height", size);
    svg.setAttribute("aria-hidden", "true");
  }
  return span;
}
