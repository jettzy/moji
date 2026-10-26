// Иконки из primitives/icons (round/line), подключаются как текст SVG и красятся через currentColor.
import arrowUp from "../../primitives/icons/round/line/arrow-up.svg?raw";
import arrowRotate from "../../primitives/icons/round/line/arrow-rotate-cw-up.svg?raw";
import bin from "../../primitives/icons/round/line/bin.svg?raw";
import check from "../../primitives/icons/round/line/check.svg?raw";
import checkCircle from "../../primitives/icons/round/line/check-circle.svg?raw";
import chevronLeft from "../../primitives/icons/round/line/chevron-left.svg?raw";
import chatBubbles from "../../primitives/icons/round/line/chat-bubbles.svg?raw";
import cloudUp from "../../primitives/icons/round/line/cloud-arrow-up.svg?raw";
import copy from "../../primitives/icons/round/line/copy.svg?raw";
import download from "../../primitives/icons/round/line/arrow-to-bracket-down.svg?raw";
import exclamation from "../../primitives/icons/round/line/exclamation-circle.svg?raw";
import file from "../../primitives/icons/round/line/file.svg?raw";
import gear from "../../primitives/icons/round/line/gear.svg?raw";
import magnifyingGlass from "../../primitives/icons/round/line/magnifying-glass.svg?raw";
import microchip from "../../primitives/icons/round/line/microchip.svg?raw";
import musicalNote from "../../primitives/icons/round/line/musical-note.svg?raw";
import pause from "../../primitives/icons/round/line/pause.svg?raw";
import person from "../../primitives/icons/round/line/person.svg?raw";
import play from "../../primitives/icons/round/line/play.svg?raw";
import plus from "../../primitives/icons/round/line/plus.svg?raw";
import scissors from "../../primitives/icons/round/line/scissors.svg?raw";
import sparkles from "../../primitives/icons/round/line/sparkles.svg?raw";
import x from "../../primitives/icons/round/line/x.svg?raw";

const ICONS = {
  "arrow-up": arrowUp,
  "arrow-rotate": arrowRotate,
  bin,
  check,
  "check-circle": checkCircle,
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
  "musical-note": musicalNote,
  pause,
  person,
  play,
  plus,
  scissors,
  sparkles,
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
