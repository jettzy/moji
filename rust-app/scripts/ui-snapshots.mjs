// Снимки экранов интерфейса в двух темах и двух ширинах (PLAN M17, L13).
// Запуск: npm run snapshots. Поднимает Vite с заглушкой бэкенда, открывает Chrome или Edge,
// который уже стоит на компьютере (браузер не скачивается), и кладёт PNG в snapshots/.
// Заодно проверяет: нет горизонтальной прокрутки и ошибок в консоли, подсказки полей помещаются целиком,
// обрезанный текст имеет многоточие и подсказку. Иначе завершается кодом 1.

import { mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { clickText, root, sleep, startApp } from "./lib/harness.mjs";

const outDir = join(root, "snapshots");
const THEMES = ["light", "dark"];
const SIZES = [
  { width: 640, height: 760 },
  { width: 900, height: 700 },
  { width: 1040, height: 700 },
  { width: 1400, height: 900 },
];


/** Выполняется в странице: подсказки полей, которые не помещаются, и обрезанный текст без многоточия или подсказки. */
function findTextProblems() {
  const out = [];
  const ctx = document.createElement("canvas").getContext("2d");
  for (const input of document.querySelectorAll("input")) {
    if (!input.placeholder || !input.offsetParent) continue;
    const cs = getComputedStyle(input);
    ctx.font = `${cs.fontWeight} ${cs.fontSize} ${cs.fontFamily}`;
    const have = input.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
    if (ctx.measureText(input.placeholder).width > have) out.push(`подсказка поля не помещается: «${input.placeholder}»`);
  }
  for (const el of document.querySelectorAll("body *")) {
    if (!el.offsetParent || el.closest("svg") || !el.textContent.trim()) continue;
    const cs = getComputedStyle(el);
    const clipped = (cs.overflowX === "hidden" || cs.overflowX === "auto") && el.scrollWidth > el.clientWidth + 1;
    if (clipped && (cs.textOverflow !== "ellipsis" || !(el.title || el.parentElement?.title))) {
      out.push(`текст обрезан без многоточия или подсказки: «${el.textContent.trim().slice(0, 40)}»`);
    }
  }
  return out;
}

/** Узкая запись: плеер при прокрутке, панель вопросов (открытая и свёрнутая), кнопка у выделения. */
async function narrowRecord(page, shot, problems, label) {
  await page.evaluate(() => {
    let box = document.querySelector(".player").parentElement;
    while (box && !["auto", "scroll"].includes(getComputedStyle(box).overflowY)) box = box.parentElement;
    box.scrollTop = 400;
  });
  await shot("3b-record-scrolled");

  await page.click(".ask-fab");
  await sleep(1000);
  await shot("3c-record-ask");
  // Панель целиком в окне, поле вопроса и шапка текста на виду.
  const layout = await page.evaluate(() => {
    const r = (sel) => document.querySelector(sel).getBoundingClientRect();
    return { panelTop: r(".ask-popup").top, headBottom: r(".text-head").bottom, inputBottom: r(".ask__form input").bottom, ih: innerHeight };
  });
  if (layout.inputBottom > layout.ih + 1) problems.push(`${label}/3c: поле вопроса ниже окна`);
  if (layout.headBottom > layout.panelTop + 1) problems.push(`${label}/3c: панель закрывает шапку текста`);

  await page.click(".ask__tools button[aria-label=\"Свернуть\"]");
  await shot("3d-record-ask-min");
  await page.click(".ask__tools button[aria-label=\"Закрыть\"]");

  await page.evaluate(() => {
    const els = document.querySelectorAll(".seg__text");
    els[3].scrollIntoView({ block: "center" });
    const range = document.createRange();
    range.setStart(els[3].firstChild, 2);
    range.setEnd(els[4].firstChild, Math.min(20, els[4].firstChild.length));
    const sel = window.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  });
  await sleep(400);
  const button = await page.evaluate(() => {
    const b = document.querySelector(".ask-selection");
    if (!b || b.hidden) return null;
    const r = b.getBoundingClientRect();
    return { left: r.left, right: r.right, top: r.top, bottom: r.bottom, iw: innerWidth, ih: innerHeight };
  });
  if (!button) problems.push(`${label}/3e: кнопка «Спросить об этом» не появилась`);
  else if (button.left < 0 || button.right > button.iw || button.top < 0 || button.bottom > button.ih) problems.push(`${label}/3e: кнопка у выделения вне окна`);
  await shot("3e-record-select");
  await page.evaluate(() => window.getSelection().removeAllRanges());
}

async function main() {
  rmSync(outDir, { recursive: true, force: true });
  mkdirSync(outDir, { recursive: true });

  const app = await startApp();
  const { base, browser } = app;

  const problems = [];
  let shots = 0;

  try {
    for (const theme of THEMES) {
      for (const size of SIZES) {
        const page = await browser.newPage();
        await page.setViewport(size);
        await page.emulateMediaFeatures([{ name: "prefers-reduced-motion", value: "reduce" }]);
        const label = `${theme}-${size.width}`;
        page.on("pageerror", (e) => problems.push(`${label}: ошибка страницы: ${e.message}`));
        page.on("console", (m) => m.type() === "error" && problems.push(`${label}: консоль: ${m.text()}`));

        const shot = async (name) => {
          await sleep(400);
          const overflow = await page.evaluate(() => {
            const main = document.querySelector(".main");
            return main ? main.scrollWidth - main.clientWidth : 0;
          });
          if (overflow > 1) problems.push(`${label}/${name}: горизонтальная прокрутка на ${overflow} px`);
          for (const text of await page.evaluate(findTextProblems)) problems.push(`${label}/${name}: ${text}`);
          await page.screenshot({ path: join(outDir, `${label}-${name}.png`) });
          shots += 1;
        };

        await page.goto(`${base}?theme=${theme}`, { waitUntil: "networkidle0" });
        await page.waitForSelector(".setup-list .setup-row", { timeout: 8000 });
        await shot("1-setup");

        await clickText(page, ".setup-actions .btn", "Пропустить");
        await page.waitForSelector(".drop");
        await shot("2-home");

        const open = async (name, text, waitFor) => {
          if (!(await clickText(page, ".item", text))) return problems.push(`${label}/${name}: в списке нет записи «${text}»`);
          await page.waitForSelector(waitFor, { timeout: 5000 }).catch(() => problems.push(`${label}/${name}: экран не открылся`));
          await shot(name);
        };
        await open("3-record", "Совещание", ".transcript");
        if (size.width <= 1200) await narrowRecord(page, shot, problems, label);
        await open("4-processing", "Планёрка", ".card--queue");
        await open("5-error", "Звонок", ".empty--error");

        await page.click(".sidebar__head .btn--icon");
        await page.waitForSelector(".settings");
        await shot("6-settings");

        await page.close();
      }
    }
  } finally {
    await app.close();
  }

  console.log(`Снимков: ${shots}, папка: ${outDir}`);
  if (problems.length) {
    console.error(`Найдено замечаний: ${problems.length}`);
    for (const p of problems) console.error(` - ${p}`);
    process.exit(1);
  }
  console.log("Замечаний нет: горизонтальной прокрутки и ошибок в консоли не найдено.");
}

main().catch((e) => {
  console.error(e.message ?? e);
  process.exit(1);
});
