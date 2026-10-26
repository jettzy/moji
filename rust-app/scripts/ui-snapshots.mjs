// Снимки экранов интерфейса в двух темах и двух ширинах (PLAN M17).
// Запуск: npm run snapshots. Поднимает Vite с заглушкой бэкенда, открывает Chrome или Edge,
// который уже стоит на компьютере (браузер не скачивается), и кладёт PNG в snapshots/.
// Заодно проверяет: нет горизонтальной прокрутки и ошибок в консоли, подсказки полей помещаются целиком,
// обрезанный текст имеет многоточие и подсказку. Иначе завершается кодом 1.

import { existsSync, mkdirSync, rmSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { createServer } from "vite";
import puppeteer from "puppeteer-core";

const root = fileURLToPath(new URL("..", import.meta.url));
const outDir = join(root, "snapshots");
const THEMES = ["light", "dark"];
const SIZES = [
  { width: 900, height: 700 },
  { width: 1040, height: 700 },
  { width: 1400, height: 900 },
];

function findBrowser() {
  const candidates = [
    process.env.CHROME_PATH,
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
    "/usr/bin/google-chrome",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ];
  const found = candidates.find((p) => p && existsSync(p));
  if (!found) throw new Error("Не найден Chrome или Edge. Укажите путь в переменной CHROME_PATH.");
  return found;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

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

/** Нажимает первую кнопку или пункт, в тексте которого есть `text`. */
const clickText = (page, selector, text) =>
  page.evaluate(
    (selector, text) => {
      const el = [...document.querySelectorAll(selector)].find((e) => e.textContent.includes(text));
      el?.click();
      return Boolean(el);
    },
    selector,
    text,
  );

async function main() {
  rmSync(outDir, { recursive: true, force: true });
  mkdirSync(outDir, { recursive: true });

  const server = await createServer({ root: join(root, "src"), configFile: join(root, "vite.config.js"), server: { port: 1421, strictPort: false }, logLevel: "error" });
  await server.listen();
  const base = server.resolvedUrls.local[0];
  const browser = await puppeteer.launch({ executablePath: findBrowser(), headless: true });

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
        await open("4-processing", "Планёрка", ".card--queue");
        await open("5-error", "Звонок", ".empty--error");

        await page.click(".sidebar__head .btn--icon");
        await page.waitForSelector(".settings");
        await shot("6-settings");

        await page.close();
      }
    }
  } finally {
    await browser.close();
    await server.close();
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
