// Скриншоты для README: npm run shots:readme. Кладёт PNG в docs/screenshots/.
// Снимает интерфейс на заглушке бэкенда (src/mock.js), поэтому все записи и имена на снимках вымышленные.

import { mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { clickText, root, sleep, startApp } from "./lib/harness.mjs";

const outDir = join(root, "..", "docs", "screenshots");
const SIZE = { width: 1400, height: 860 };

/** Открывает приложение в нужной теме и проходит экран подготовки. */
async function openHome(browser, base, theme) {
  const page = await browser.newPage();
  await page.setViewport(SIZE);
  await page.emulateMediaFeatures([{ name: "prefers-reduced-motion", value: "reduce" }]);
  await page.goto(`${base}?theme=${theme}`, { waitUntil: "networkidle0" });
  await page.waitForSelector(".setup-list .setup-row", { timeout: 8000 });
  return page;
}

async function skipSetup(page) {
  await clickText(page, ".setup-actions .btn", "Пропустить");
  await page.waitForSelector(".drop");
}

async function openRecord(page, text, selector) {
  if (!(await clickText(page, ".item", text))) throw new Error(`В списке нет записи «${text}»`);
  await page.waitForSelector(selector, { timeout: 5000 });
}

/** Задаёт вопрос и ждёт ответ с отрезками записи. */
async function ask(page, question) {
  await page.type(".ask__form input", question);
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.body.textContent.includes("Где это звучит"), { timeout: 15000 });
}

async function main() {
  rmSync(outDir, { recursive: true, force: true });
  mkdirSync(outDir, { recursive: true });
  const { base, browser, close } = await startApp();

  const shot = async (page, name) => {
    await sleep(500);
    await page.screenshot({ path: join(outDir, `${name}.png`) });
    console.log(`${name}.png`);
  };

  try {
    const light = await openHome(browser, base, "light");
    await shot(light, "setup");

    await skipSetup(light);
    // Без предупреждения «модель не скачана»: на снимках приложение уже готово к работе.
    await clickText(light, ".btn", "Скачать");
    await light.waitForFunction(() => !/модель распознавания/i.test(document.body.textContent), { timeout: 30000 });
    await shot(light, "home");

    await openRecord(light, "Совещание", ".transcript");
    await ask(light, "Что решили по бюджету?");
    await shot(light, "record");

    await light.click(".seg");
    await light.waitForSelector(".seg--active");
    const transcript = await light.$(".transcript");
    const box = await transcript.boundingBox();
    if (!box) throw new Error("На экране нет области расшифровки");
    await light.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await light.mouse.wheel({ deltaY: 620 });
    await light.waitForFunction(() => document.querySelector(".transcript").scrollTop > 200 &&
      !document.querySelector(".to-current").hidden);
    await light.mouse.move(0, 0);
    await shot(light, "record-current");

    await light.click(".sidebar__head .btn--icon");
    await light.waitForSelector(".settings");
    await shot(light, "settings");
    await light.close();

    const dark = await openHome(browser, base, "dark");
    await skipSetup(dark);
    await openRecord(dark, "Совещание", ".transcript");
    await shot(dark, "record-dark");
    await dark.close();
  } finally {
    await close();
  }
}

main().catch((e) => {
  console.error(e.message ?? e);
  process.exit(1);
});
