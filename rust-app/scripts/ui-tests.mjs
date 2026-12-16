// Проверка поведения интерфейса в настоящем браузере (PLAN L13). Запуск: npm run test:ui.
// Поднимает Vite с заглушкой бэкенда (`src/mock.js`), открывает Chrome или Edge, который уже стоит
// на компьютере, и прогоняет сценарии. Каждый сценарий идёт в своём чистом профиле браузера.
// Ошибка в консоли страницы тоже считается провалом. Код выхода 1, если что-то упало.

import { fileURLToPath } from "node:url";
import { clickText, sleep, startApp } from "./lib/harness.mjs";
import { findTextProblems } from "./lib/text-problems.mjs";

const tests = [];
const test = (name, fn) => tests.push({ name, fn });

const check = (cond, message) => {
  if (!cond) throw new Error(message);
};

/** Ждёт, пока `fn` в странице вернёт правду; иначе падает с понятным сообщением. */
async function until(page, fn, what, timeout = 8000, ...args) {
  try {
    await page.waitForFunction(fn, { timeout }, ...args);
  } catch {
    throw new Error(`не дождались: ${what}`);
  }
}

const text = (page, selector) => page.$eval(selector, (e) => e.textContent.trim().replace(/\s+/g, " ")).catch(() => null);
const count = (page, selector) => page.$$eval(selector, (els) => els.length);

let base;

/** Открывает главную: пропускает экран подготовки. */
async function openHome(page, { theme = "light" } = {}) {
  await page.goto(`${base}?theme=${theme}`, { waitUntil: "networkidle0" });
  await page.waitForSelector(".setup-row");
  await clickText(page, ".setup-actions .btn", "Пропустить");
  await page.waitForSelector(".drop");
}

async function openRecord(page, name) {
  const ok = await clickText(page, ".item", name);
  check(ok, `в списке нет записи «${name}»`);
  await page.waitForSelector(".transcript");
}

// ---------- подготовка к работе ----------

test("скачивание: при обрыве связи видно уведомление и ход продолжается", async (page) => {
  await page.goto(`${base}?theme=light`, { waitUntil: "networkidle0" });
  await page.waitForSelector(".setup-row");
  await clickText(page, ".setup-actions .btn", "Скачать");
  await until(page, () => /Связь прервалась/.test(document.querySelector(".setup-row__progress")?.textContent ?? ""), "уведомление об обрыве связи", 20000);
  const notice = await text(page, ".setup-row__progress");
  check(/попытка 1 из 5/.test(notice), `в уведомлении нет номера попытки: ${notice}`);
  await until(page, () => /\d+%/.test(document.querySelector(".setup-row__progress")?.textContent ?? "") && !/Связь прервалась/.test(document.querySelector(".setup-row__progress").textContent), "возврат к ходу скачивания", 15000);
});

test("подготовка: кнопки не пересоздаются во время хода, фокус на «Остановить» держится", async (page) => {
  await page.goto(`${base}?theme=light`, { waitUntil: "networkidle0" });
  await page.waitForSelector(".setup-row");
  await clickText(page, ".setup-actions .btn", "Скачать");
  await until(page, () => [...document.querySelectorAll(".setup-actions .btn")].some((b) => b.textContent.includes("Остановить")), "кнопка «Остановить»");
  const same = await page.evaluate(async () => {
    const stop = () => [...document.querySelectorAll(".setup-actions .btn")].find((b) => b.textContent.includes("Остановить"));
    const first = stop();
    first.focus();
    await new Promise((r) => setTimeout(r, 1500));
    return first === stop() && document.activeElement === first;
  });
  check(same, "кнопка «Остановить» пересоздалась или потеряла фокус за время скачивания");
  await page.keyboard.press("Enter");
  await until(page, () => [...document.querySelectorAll(".setup-actions .btn")].some((b) => b.textContent.includes("Скачать")), "остановка с клавиатуры");
});

test("подготовка: другую модель Whisper можно сделать основной, порядок строк не меняется", async (page) => {
  await page.goto(`${base}?theme=light`, { waitUntil: "networkidle0" });
  await page.waitForSelector(".setup-row");
  const rows = () => page.$$eval(".setup-row", (els) => els.filter((e) => e.textContent.includes("Whisper")).map((e) => [e.querySelector(".setup-row__title").textContent, e.querySelector(".check").checked]));
  const before = (await rows()).map((r) => r[0].replace("Нужно для работы", ""));
  const large = await page.evaluateHandle(() => [...document.querySelectorAll(".setup-row")].find((e) => e.textContent.includes("large-v3")));
  await (await large.$(".setup-row__use")).click();
  await until(page, () => [...document.querySelectorAll(".setup-row")].find((e) => e.textContent.includes("large-v3"))?.textContent.includes("Нужно для работы"), "large-v3 стала обязательной");
  const after = await rows();
  check(JSON.stringify(after.map((r) => r[0].replace("Нужно для работы", ""))) === JSON.stringify(before), `порядок изменился: ${after.map((r) => r[0])}`);
  check(after[2][1] && !after[0][1], `отметки после выбора: ${JSON.stringify(after)}`);
  // Сняли обязательную: подпись внизу предупреждает.
  await page.click(".setup-row:nth-child(3) .check");
  await until(page, () => /Отметьте распознавание/.test(document.querySelector(".setup-footer")?.textContent ?? ""), "предупреждение про снятую обязательную модель");
});

test("главная: предупреждает, что выбранная модель не скачана, и скачивает её", async (page) => {
  await openHome(page);
  await until(page, () => /не\sскачана/.test(document.querySelector(".model-warn")?.textContent ?? ""), "предупреждение на главной");
  await clickText(page, ".model-warn .btn", "Скачать");
  await until(page, () => /Скачиваю/.test(document.querySelector(".model-warn")?.textContent ?? ""), "ход скачивания в предупреждении");
  await until(page, () => !document.querySelector(".model-warn"), "предупреждение исчезло после скачивания", 30000);
});

// ---------- запись ----------

test("снимки: подсказка поиска помещается, настоящее переполнение обнаруживается", async (page) => {
  await openHome(page);
  await page.evaluate(() => document.fonts.ready);
  for (const width of [900, 1040, 1400]) {
    await page.setViewport({ width, height: 900 });
    const problems = await page.evaluate(findTextProblems);
    check(problems.length === 0, `${width} px: ${problems.join("; ")}`);
  }
  // Сужаем настоящее поле: проверка должна отличать обрезание от внутренних отступов.
  const placeholder = await page.$eval(".search__input", (input) => {
    input.style.width = "120px";
    return input.placeholder;
  });
  const problems = await page.evaluate(findTextProblems);
  check(problems.includes(`подсказка поля не помещается: «${placeholder}»`), "настоящее переполнение подсказки не обнаружено");
});

test("список: поиск по названиям фильтрует и сбрасывается", async (page) => {
  await openHome(page);
  const all = await count(page, ".item");
  check(all >= 5, `в списке мало записей: ${all}`);
  await page.type(".search__input", "лек");
  await until(page, () => document.querySelectorAll(".item").length === 1, "один результат поиска");
  check((await text(page, ".item__name")).startsWith("Лекция"), "нашлась не та запись");
  await page.type(".search__input", "ёжик");
  await until(page, () => document.querySelector(".sidebar__empty")?.textContent.includes("нет"), "сообщение «ничего не найдено»");
  await page.click(".search__clear");
  await until(page, (n) => document.querySelectorAll(".item").length === n, "полный список после очистки", 8000, all);
});

test("запись: переименование по Enter обновляет заголовок и список", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.click(".record-title__edit");
  await page.$eval(".record-title__input", (i) => i.select());
  await page.keyboard.type("  Итоги   релиза ");
  await page.keyboard.press("Enter");
  await until(page, () => document.querySelector(".record-title")?.textContent === "Итоги релиза", "новый заголовок");
  check((await page.$$eval(".item__name", (els) => els.map((e) => e.textContent))).includes("Итоги релиза"), "список не обновился");
});

test("запись: имя говорящего меняется на месте, плеер не сбрасывается", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  // Ставим позицию плеера щелчком по дорожке: после переименования она должна остаться.
  const box = await (await page.$(".player .range")).boundingBox();
  await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
  const before = await text(page, ".player__time");
  check(before !== "0:00", `позиция плеера не сдвинулась: ${before}`);
  await page.click("button.speaker-tag");
  await clickText(page, ".menu__item", "Переименовать");
  await page.waitForSelector(".speaker-tag__input");
  await page.keyboard.type("Анна");
  await page.keyboard.press("Enter");
  await until(page, () => document.querySelector("button.speaker-tag")?.textContent.trim() === "Анна", "новое имя в метке");
  check((await page.$$eval(".seg__who", (els) => els.some((e) => e.textContent === "Анна"))), "имя не попало в текст");
  check((await text(page, ".player__time")) === before, "плеер сбросился при переименовании");
});

test("перемотка: 15 секунд вперёд и 10 назад, кнопки недоступны на границах", async (page) => {
  await page.setViewport({ width: 900, height: 600 });
  await openHome(page);
  await openRecord(page, "Совещание");
  const back = ".player__back";
  const forward = ".player__forward";
  check(await count(page, back) === 1 && await count(page, forward) === 1, "нет кнопок перемотки");
  check(await page.$$eval(`${back}, ${forward}`, (buttons) => buttons.every((b) => b.querySelector("svg") && !b.innerText.trim() && b.getAttribute("aria-label"))), "на кнопках перемотки должны быть только иконки с доступными названиями");
  const disabled = (sel) => page.$eval(sel, (b) => b.disabled);
  const slider = ".player .range";
  const time = () => page.$eval(slider, (el) => Number(el.getAttribute("aria-valuenow")));
  check(await disabled(back) && !(await disabled(forward)), "в начале можно перемотать только вперёд");
  await page.click(forward);
  check(await time() === 15 && await text(page, ".player__time") === "0:15", "перемотка вперёд не обновила позицию на 15 секунд");
  await page.focus(back);
  await page.keyboard.press("Enter");
  check(await time() === 5, "перемотка назад с клавиатуры не сдвинула позицию на 10 секунд");
  await page.click(back);
  check(await time() === 0 && await disabled(back), "перемотка назад не остановилась в начале");

  const end = await page.$eval(slider, (el) => Number(el.getAttribute("aria-valuemax")));
  const box = await (await page.$(slider)).boundingBox();
  await page.mouse.click(box.x + box.width * (1 - 5 / end), box.y + box.height / 2);
  await page.click(forward);
  check(await time() === end && await disabled(forward) && !(await disabled(back)), "перемотка вперёд не остановилась в конце");
  check(await page.$eval(".player__play", (b) => b.getAttribute("aria-label") === "Воспроизвести"), "перемотка сняла паузу");
});

test("перемотка: учитывает длительность аудиофайла и недоступна без звука", async (page) => {
  await page.goto(base);
  const result = await page.evaluate(async () => {
    const { createPlayer } = await import("/views/player.js");
    const player = createPlayer({ durationMs: 60000, waitForSource: true });
    const back = player.el.querySelector(".player__back");
    const forward = player.el.querySelector(".player__forward");
    const locating = back.disabled && forward.disabled;
    // WAV с 20 секундами тишины вместо файла пользователя.
    const wave = new Uint8Array(44 + 20 * 8000).fill(128, 44);
    const header = new DataView(wave.buffer);
    for (const [offset, tag] of [[0, "RIFF"], [8, "WAVEfmt "], [36, "data"]]) {
      wave.set(new TextEncoder().encode(tag), offset);
    }
    for (const [offset, value] of [[4, wave.length - 8], [16, 16], [24, 8000], [28, 8000], [40, wave.length - 44]]) {
      header.setUint32(offset, value, true);
    }
    for (const [offset, value] of [[20, 1], [22, 1], [32, 1], [34, 8]]) header.setUint16(offset, value, true);
    const url = URL.createObjectURL(new Blob([wave], { type: "audio/wav" }));
    const Audio = window.Audio;
    let audio;
    window.Audio = function (src) { return (audio = new Audio(src)); };
    try {
      player.setSource(url);
      const loading = back.disabled && forward.disabled;
      await new Promise((resolve, reject) => {
        audio.addEventListener("loadedmetadata", resolve, { once: true });
        audio.addEventListener("error", reject, { once: true });
      });
      forward.click();
      const first = audio.currentTime;
      forward.click();
      const end = audio.currentTime;
      const atEnd = forward.disabled && !back.disabled;
      back.click();
      const afterBack = audio.currentTime;
      const paused = audio.paused;
      // Браузер может уточнить длительность уже после загрузки метаданных.
      Object.defineProperty(audio, "duration", { value: 18 });
      audio.dispatchEvent(new Event("durationchange"));
      forward.click();
      const revisedEnd = audio.currentTime;
      const atRevisedEnd = forward.disabled && !back.disabled;
      player.fail();
      return { locating, loading, first, end, atEnd, afterBack, paused, revisedEnd, atRevisedEnd, failed: back.disabled && forward.disabled };
    } finally {
      player.destroy();
      URL.revokeObjectURL(url);
      window.Audio = Audio;
    }
  });
  check(result.locating && result.loading, "кнопки доступны до загрузки звука");
  check(result.first === 15 && result.end === 20 && result.atEnd && result.afterBack === 10, `неверная позиция аудио: ${JSON.stringify(result)}`);
  check(result.revisedEnd === 18 && result.atRevisedEnd, "перемотка не учла уточнённую длительность");
  check(result.paused && result.failed, "не сохранилась пауза или кнопки доступны при ошибке звука");
});

test("запись: в узком окне плеер остаётся на виду при прокрутке, пауза доступна", async (page) => {
  await page.setViewport({ width: 900, height: 420 });
  await openHome(page);
  await openRecord(page, "Совещание");
  const scrolled = await page.evaluate(() => {
    let box = document.querySelector(".player").parentElement;
    while (box && getComputedStyle(box).overflowY !== "auto" && getComputedStyle(box).overflowY !== "scroll") box = box.parentElement;
    box.scrollTop = Math.round((box.scrollHeight - box.clientHeight) * 0.6);
    return box.scrollTop;
  });
  check(scrolled > 100, `страница не прокрутилась (${scrolled}), проверка бессмысленна`);
  await until(page, () => document.querySelector(".text-head--stuck"), "шапка текста прилипла");
  check(await page.$eval(".speakers__hint", (el) => getComputedStyle(el).display === "none"), "подсказка про говорящих не спрятана при прокрутке");
  check(await page.$eval(".player__speed", (el) => el.getBoundingClientRect().width > 0), "выбор скорости пропал у прилипшего плеера");
  const gap = await page.evaluate(() => {
    const p = document.querySelector(".player").getBoundingClientRect();
    const t = document.querySelector(".text-head").getBoundingClientRect();
    const page = document.querySelector(".page");
    const pad = parseFloat(getComputedStyle(page).paddingTop);
    return { top: Math.round(p.top - page.parentElement.getBoundingClientRect().top - pad), over: Math.round(t.top - p.bottom) };
  });
  check(gap.top <= 1 && gap.top >= -1, `отступ прилипшего плеера от верха не равен отступу заголовка (разница ${gap.top} px)`);
  check(gap.over >= -1, `шапка текста наложилась на плеер: ${gap.over}`);
  await page.click(".player__play");
  check(await page.$eval(".player__play", (b) => b.getAttribute("aria-label")) === "Пауза", "пауза из прилипшего плеера не сработала");
  // Во время игры текст сам едет к звучащей фразе (O1.5) и сбивал бы замер ниже: останавливаем.
  await page.click(".player__play");
  // Сворачивание подсказки укорачивает страницу: прокрутка не должна дёргаться туда-обратно у порога.
  const shaky = await page.evaluate(async () => {
    let box = document.querySelector(".player").parentElement;
    while (box && !["auto", "scroll"].includes(getComputedStyle(box).overflowY)) box = box.parentElement;
    const wait = (ms) => new Promise((r) => setTimeout(r, ms));
    const head = document.querySelector(".text-head");
    box.scrollTop = 0;
    await wait(200);
    let flips = 0;
    let last = head.classList.contains("text-head--stuck");
    let jumps = 0;
    for (let y = 0; y <= 400; y += 10) {
      box.scrollTop = y;
      await wait(30);
      const a = box.scrollTop;
      await wait(50);
      if (box.scrollTop !== a) jumps++;
      const now = head.classList.contains("text-head--stuck");
      if (now !== last) { flips++; last = now; }
    }
    return { flips, jumps };
  });
  check(shaky.jumps === 0 && shaky.flips <= 1, `прокрутка дёргается у порога сворачивания подсказки: ${JSON.stringify(shaky)}`);
  await page.setViewport({ width: 1280, height: 760 });
});

test("запись: в узком окне вопросы делят экран, высота меняется, до низа панель сворачивается", async (page) => {
  await page.setViewport({ width: 900, height: 760 });
  await openHome(page);
  await openRecord(page, "Совещание");
  const shown = (sel) => page.$eval(sel, (el) => el.getBoundingClientRect().width > 0 && getComputedStyle(el).display !== "none");
  const rect = (sel) => page.$eval(sel, (el) => { const r = el.getBoundingClientRect(); return { top: r.top, bottom: r.bottom, height: r.height, left: r.left, right: r.right }; });
  const height = async () => (await rect(".ask-popup")).height;
  /** Всё нужное на виду: шапка текста не под панелью, поле вопроса в окне и внутри панели. */
  const layoutOk = async (when) => {
    const panel = await rect(".ask-popup");
    const head = await rect(".text-head");
    const player = await rect(".player");
    check(head.bottom <= panel.top + 1, `${when}: панель закрывает шапку текста (поиск, говорящие): шапка до ${head.bottom}, панель с ${panel.top}`);
    check(head.top >= player.bottom - 1, `${when}: шапка текста наползла на плеер`);
    for (const sel of [".tsearch__input", "button.speaker-tag", ".speakers .btn"]) {
      const r = await rect(sel);
      check(r.bottom <= panel.top + 1 && r.top >= player.bottom - 1, `${when}: ${sel} закрыт панелью или плеером`);
    }
    const input = await rect(".ask__form input");
    check(input.top >= panel.top && input.bottom <= 760 && input.bottom <= panel.bottom, `${when}: поле вопроса вне видимой области: ${JSON.stringify(input)}`);
    check(panel.bottom <= 761 && panel.bottom >= 759, `${when}: панель не у нижнего края: ${panel.bottom}`);
    check(panel.left <= 270, `${when}: панель не на всю ширину области: ${panel.left}`);
  };
  const drag = async (toY) => {
    const g = await rect(".ask__grip");
    const x = (g.left + g.right) / 2;
    await page.mouse.move(x, g.top + 6);
    await page.mouse.down();
    await page.mouse.move(x, toY, { steps: 8 });
    await page.mouse.up();
    await sleep(200);
  };

  check(await shown(".ask-fab"), "кнопки «Вопросы» нет в узком окне");
  check(!(await shown(".ask-popup")), "панель вопросов открыта без нажатия");
  const fabBg = () => page.$eval(".ask-fab", (el) => getComputedStyle(el).backgroundColor);
  const before = await fabBg();
  await page.hover(".ask-fab");
  check(/^rgb\(/.test(await fabBg()) && (await fabBg()) === before, "при наведении кнопка «Вопросы» меняет фон (становится прозрачной)");
  await page.click(".ask-fab");
  await until(page, () => document.querySelector(".ask-popup--open"), "панель вопросов открылась");
  check(!(await shown(".ask-fab")), "кнопка «Вопросы» осталась при открытой панели");
  await until(page, () => document.activeElement === document.querySelector(".ask__form input"), "фокус в поле вопроса после открытия");
  await sleep(900); // страница плавно прокручивается так, чтобы шапка текста встала под плеером
  await layoutOk("после открытия");
  const share = (await height()) / 760;
  check(share > 0.3 && share < 0.55, `панель не занимает примерно половину высоты: ${share}`);

  // Вверх до упора: поле вопроса остаётся на виду, шапка текста не закрыта.
  await drag(0);
  const tall = await height();
  check(tall > share * 760 + 20, `ручка вверх не увеличила панель: ${tall}`);
  await layoutOk("в полный размер");

  // Вниз: высота уменьшается, а у самого низа панель сворачивается до заголовка и строки ввода, а не закрывается.
  let g = await rect(".ask__grip");
  await drag(g.top + 6 + 80);
  const mid = await height();
  check(mid < tall - 40 && mid > 150, `ручка вниз не уменьшила панель: ${tall} -> ${mid}`);
  g = await rect(".ask__grip");
  await drag(759);
  check(await page.$eval(".ask-popup", (el) => el.classList.contains("ask-popup--open") && el.classList.contains("ask-popup--min")), "дотянутая до низа панель должна свернуться, а не закрыться");
  check(!(await shown(".ask__log")), "лента не спряталась при сворачивании");
  check(await shown(".ask__form input"), "поле вопроса пропало при сворачивании");
  check(!(await shown(".ask-fab")), "кнопка «Вопросы» вернулась при сворачивании, а должна только при закрытии");
  check((await height()) < 160, `свёрнутая панель слишком высокая: ${await height()}`);

  // Из свёрнутого вида панель тянется вверх обратно.
  await drag(300);
  check(await page.$eval(".ask-popup", (el) => !el.classList.contains("ask-popup--min")), "панель не развернулась при вытягивании вверх");
  await layoutOk("после разворачивания");

  // Высота запоминается.
  const saved = await height();
  await page.reload();
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.click(".ask-fab");
  await until(page, () => document.querySelector(".ask-popup--open"), "панель открылась после перезагрузки");
  await sleep(900); // высота уточняется после плавной прокрутки страницы
  check(Math.abs((await height()) - saved) < 8, `высота панели не запомнилась: было ${saved}, стало ${await height()}`);

  // Кнопки панели: свернуть, развернуть, закрыть.
  await page.click(".ask__tools button[aria-label=\"Свернуть\"]");
  check(!(await shown(".ask__log")) && (await shown(".ask__form input")), "кнопка «Свернуть» не оставила только заголовок и поле");
  await page.click(".ask__tools button[aria-label=\"Развернуть\"]");
  check(await shown(".ask__log"), "кнопка «Развернуть» не вернула ленту");
  await page.type(".ask__form input", "О чём запись?");
  await page.keyboard.press("Enter");
  await page.click(".ask__tools button[aria-label=\"Закрыть\"]");
  check(!(await shown(".ask-popup")), "крестик не закрыл панель вопросов");
  check(await shown(".ask-fab"), "кнопка «Вопросы» не вернулась после закрытия крестиком");
  await until(page, () => document.querySelector(".ask-fab--new"), "метка нового ответа на кнопке", 15000);
  await page.click(".ask-fab");
  await page.keyboard.press("Escape");
  check(!(await shown(".ask-popup")), "Esc не закрыл панель вопросов");

  // Низкое окно: панель не заходит на шапку текста и там.
  await page.setViewport({ width: 900, height: 480 });
  await sleep(200);
  await page.click(".ask-fab");
  await sleep(900);
  const lowPanel = await rect(".ask-popup");
  const lowHead = await rect(".text-head");
  check(lowHead.bottom <= lowPanel.top + 1, `в низком окне панель закрывает шапку текста: ${lowHead.bottom} > ${lowPanel.top}`);
  const lowInput = await rect(".ask__form input");
  check(lowInput.bottom <= 480 && lowInput.top >= lowPanel.top, "в низком окне поле вопроса вне видимой области");

  await page.setViewport({ width: 1280, height: 760 });
  check(!(await shown(".ask-fab")) && (await shown(".ask-popup")), "в широком окне панель должна стоять колонкой без кнопки");
  const wideInput = await rect(".ask__form input");
  check(wideInput.bottom <= 760, "в широком окне поле вопроса вне видимой области");
});

test("запись: при коротком тексте панель вопросов в узком окне стоит у нижнего края окна", async (page) => {
  // Окно выше всей записи: раньше панель вставала сразу под текстом, а ниже оставалась пустота.
  await page.setViewport({ width: 900, height: 2000 });
  await openHome(page);
  await openRecord(page, "Совещание");
  const edge = () => page.evaluate(() => {
    const main = document.querySelector(".main").getBoundingClientRect();
    return { panel: document.querySelector(".ask-popup").getBoundingClientRect().bottom, main: main.bottom };
  });
  await page.click(".ask-fab");
  await until(page, () => document.querySelector(".ask-popup--open"), "панель вопросов открылась");
  await sleep(300);
  let r = await edge();
  check(Math.abs(r.panel - r.main) <= 1, `открытая панель не у нижнего края: ${r.panel} при крае ${r.main}`);
  await page.click(".ask__tools .ask__popup-only");
  await until(page, () => document.querySelector(".ask-popup--min"), "панель свернулась");
  r = await edge();
  check(Math.abs(r.panel - r.main) <= 1, `свёрнутая панель не у нижнего края: ${r.panel} при крае ${r.main}`);
});

test("запись: выделенный текст — кнопка «Спросить об этом» кладёт цитату в вопрос", async (page) => {
  await page.setViewport({ width: 900, height: 760 });
  await openHome(page);
  await openRecord(page, "Совещание");
  const rect = (sel, i = 0) => page.$$eval(sel, (els, k) => { const r = els[k].getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; }, i);
  const visible = (sel) => page.$eval(sel, (el) => !el.hidden && getComputedStyle(el).display !== "none" && el.getBoundingClientRect().width > 0);
  const selected = () => page.evaluate(() => String(window.getSelection()));
  /** Тянет мышью от начала одной реплики до конца другой. */
  const dragText = async (from, to) => {
    await page.evaluate((i) => document.querySelectorAll(".seg__text")[i].scrollIntoView({ block: "center" }), from);
    await sleep(200);
    const a = await rect(".seg__text", from);
    const b = await rect(".seg__text", to);
    await page.mouse.move(a.x + 2, a.y + a.h / 2);
    await page.mouse.down();
    await page.mouse.move(b.x + Math.min(b.w - 4, 160), b.y + b.h / 2, { steps: 10 });
    await page.mouse.up();
    await sleep(250);
  };

  // Выделение внутри одной реплики.
  await dragText(1, 1);
  check((await selected()).trim().length > 3, "мышью не выделился текст реплики");
  check(await visible(".ask-selection"), "кнопка «Спросить об этом» не появилась у выделения");
  const box = await rect(".ask-selection");
  check(box.x >= 0 && box.y >= 0 && box.x + box.w <= 900 && box.y + box.h <= 760, `кнопка вне окна: ${JSON.stringify(box)}`);
  check((await page.$eval(".player__play", (b) => b.getAttribute("aria-label"))) === "Воспроизвести", "выделение текста запустило воспроизведение");
  const first = (await selected()).trim().replace(/\s+/g, " ");
  await page.click(".ask-selection");
  await until(page, () => document.querySelector(".ask-popup--open"), "панель вопросов не открылась по кнопке");
  const value = () => page.$eval(".ask__form input", (el) => el.value);
  check((await value()).startsWith("Про фрагмент «"), `цитата не попала в поле: ${await value()}`);
  check((await value()).includes(first.split(" ")[0]), `в цитате нет выделенного текста: ${await value()}`);
  check(!(await visible(".ask-selection")), "кнопка осталась после нажатия");
  check((await selected()) === "", "выделение не сбросилось после вопроса");
  await until(page, () => document.activeElement === document.querySelector(".ask__form input"), "фокус не в поле вопроса");
  check(await page.$eval(".ask__form input", (el) => el.selectionStart === el.value.length), "курсор не в конце цитаты");

  // Выделение через несколько реплик: во вставке нет времени и меток говорящих.
  await page.click(".ask__tools button[aria-label=\"Закрыть\"]");
  await dragText(0, 2);
  check(await visible(".ask-selection"), "кнопка не появилась при выделении через несколько реплик");
  await page.click(".ask-selection");
  await until(page, () => document.querySelector(".ask-popup--open"), "панель не открылась по кнопке (несколько реплик)");
  const multi = await value();
  check(!/\d:\d\d/.test(multi), `в цитате осталось время: ${multi}`);
  check(!/Говорящий/.test(multi), `в цитате остались метки говорящих: ${multi}`);
  check(multi.length > 60, `цитата из нескольких реплик слишком короткая: ${multi}`);

  // Выделение вне расшифровки кнопку не показывает.
  await page.click(".ask__tools button[aria-label=\"Закрыть\"]");
  await page.evaluate(() => {
    const title = document.querySelector(".record-title");
    const range = document.createRange();
    range.selectNodeContents(title);
    window.getSelection().removeAllRanges();
    window.getSelection().addRange(range);
  });
  await sleep(300);
  check(!(await visible(".ask-selection")), "кнопка появилась при выделении заголовка записи");

  // Широкое окно: панель стоит колонкой, цитата попадает в поле.
  await page.evaluate(() => window.getSelection().removeAllRanges());
  await page.setViewport({ width: 1280, height: 760 });
  await sleep(300);
  await dragText(1, 1);
  check(await visible(".ask-selection"), "в широком окне кнопка не появилась");
  await page.click(".ask-selection");
  await sleep(200);
  check((await value()).startsWith("Про фрагмент «"), "в широком окне цитата не попала в поле");
  check(!(await page.$(".ask-popup--open")), "в широком окне панель не должна открываться окном");
  check(await page.evaluate(() => document.activeElement === document.querySelector(".ask__form input")), "в широком окне фокус не в поле вопроса");
});

test("говорящие: объединение двоих, смена говорящего у реплики, имя сохраняется", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  const tags = () => page.$$eval("button.speaker-tag", (els) => els.map((e) => e.textContent.trim()));
  check((await tags()).length === 3, `меток: ${await tags()}`);
  check(/может ошибаться/.test(await text(page, ".speakers__hint")), "нет подсказки, что разметка может ошибаться");
  // Даём имя третьему и объявляем его тем же человеком, что второй: имя переезжает.
  await (await page.$$("button.speaker-tag"))[2].click();
  await clickText(page, ".menu__item", "Переименовать");
  await page.waitForSelector(".speaker-tag__input");
  await page.keyboard.type("Игорь");
  await page.keyboard.press("Enter");
  await until(page, () => document.querySelectorAll("button.speaker-tag")[2]?.textContent.trim() === "Игорь", "имя третьего");
  await (await page.$$("button.speaker-tag"))[2].click();
  // Текст прокручивается сам во время воспроизведения: открытое меню от этого не закрывается.
  await page.$eval(".transcript", (t) => { t.scrollTop += 120; t.dispatchEvent(new Event("scroll")); });
  await sleep(100);
  check((await count(page, ".menu__item")) > 0, "меню закрылось от прокрутки текста");
  check(await clickText(page, ".menu__item", "Это Говорящий 2"), "в меню нет пункта «Это Говорящий 2»");
  await until(page, () => document.querySelectorAll("button.speaker-tag").length === 2, "два говорящих после объединения");
  check((await tags())[1] === "Игорь", `имя после объединения: ${await tags()}`);
  check(/Говорящих: 2/.test(await text(page, ".record-head__meta")), "счётчик говорящих не обновился");
  // Правая кнопка по первой реплике: её сказал новый человек.
  const first = await page.$(".seg");
  await first.click({ button: "right" });
  await clickText(page, ".menu__item", "Новый говорящий");
  await until(page, () => document.querySelectorAll("button.speaker-tag").length === 3, "новый говорящий");
  check((await page.$eval(".seg .seg__who", (e) => e.textContent)) === "Говорящий 1", "первая реплика не у первого говорящего");
});

test("говорящие: меню реплики с клавиатуры, подсказку можно скрыть", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.focus(".seg:nth-child(2)");
  await page.keyboard.down("Shift");
  await page.keyboard.press("F10");
  await page.keyboard.up("Shift");
  await until(page, () => document.querySelector(".menu__title")?.textContent.includes("Кто сказал"), "меню реплики по Shift+F10");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await until(page, () => !document.querySelector(".menu"), "выбор в меню с клавиатуры");
  await page.click(".speakers__hint-close");
  await until(page, () => !document.querySelector(".speakers__hint"), "подсказка скрыта");
  await openRecord(page, "Лекция");
  await openRecord(page, "Совещание");
  check(!(await page.$(".speakers__hint")), "скрытая подсказка вернулась");
  check(!/null/.test(await text(page, ".text-head")), `в шапке текста лишнее: ${await text(page, ".text-head")}`);
});

test("вопросы: после ответа видно начало ответа, а не его конец", async (page) => {
  await page.setViewport({ width: 1280, height: 760 });
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.type(".ask__form input", "О чём запись?");
  await page.keyboard.press("Enter");
  await until(page, () => document.querySelectorAll(".ask__log .bubble--bot .hit").length >= 1, "ответ", 15000);
  const offset = await page.evaluate(() => {
    const log = document.querySelector(".ask__log");
    const q = [...log.querySelectorAll(".bubble--user")].at(-1);
    return Math.round(q.getBoundingClientRect().top - log.getBoundingClientRect().top);
  });
  check(offset >= 0 && offset < 40, `вопрос не наверху ленты: ${offset}`);
});

test("говорящие: определить заново с известным числом людей", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await clickText(page, ".speakers .btn", "Определить заново");
  await clickText(page, ".menu__item", "2 человека");
  await until(page, () => /Определяю/.test(document.querySelector(".speakers .btn")?.textContent ?? ""), "кнопка показывает ход");
  await until(page, () => document.querySelectorAll("button.speaker-tag").length === 2, "два говорящих", 8000);
  await until(page, () => /говорящих: 2/.test(document.querySelector(".notice")?.textContent ?? ""), "уведомление о готовности");
});

test("говорящие: правка разметки не сбрасывает плеер, прокрутку, поиск и вопрос (O1.1)", async (page) => {
  await page.setViewport({ width: 1280, height: 760 });
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.type(".tsearch__input", "релиз");
  await page.type(".ask__form input", "Черновик вопроса");
  await page.$eval(".transcript", (t) => { window.__transcript = t; });
  const box = await (await page.$(".player .range")).boundingBox();
  await page.mouse.click(box.x + box.width * 0.6, box.y + box.height / 2);
  const before = await text(page, ".player__time");
  // Передаём реплику, которая сейчас не звучит, другому говорящему.
  const row = (await page.$$(".seg"))[1];
  await row.click({ button: "right" });
  await clickText(page, ".menu__item", "Новый говорящий");
  await until(page, () => document.querySelectorAll("button.speaker-tag").length === 4, "четвёртый говорящий");
  check(await page.evaluate(() => document.querySelector(".transcript") === window.__transcript), "экран записи собран заново");
  check((await text(page, ".player__time")) === before, `плеер сбросился: ${before} → ${await text(page, ".player__time")}`);
  check((await page.$eval(".ask__form input", (i) => i.value)) === "Черновик вопроса", "черновик вопроса пропал");
  check((await page.$eval(".tsearch__input", (i) => i.value)) === "релиз", "запрос поиска пропал");
  check((await count(page, ".seg mark")) > 0, "подсветка поиска пропала");
  check(/Говорящих: 4/.test(await text(page, ".record-head__meta")), "шапка не обновилась");
});

test("вопросы: ответ не теряется, если уйти на другую запись и вернуться (O1.2)", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.type(".ask__form input", "Что решили по бюджету?");
  await page.keyboard.press("Enter");
  await page.waitForSelector(".bubble--status");
  await openRecord(page, "Лекция");
  await openRecord(page, "Совещание");
  await page.waitForSelector(".bubble--status");
  check(await page.$eval(".btn--send", (b) => b.disabled), "пока готовится ответ, второй вопрос задать можно");
  await until(page, () => document.querySelectorAll(".ask__log .bubble--bot .hit").length >= 1, "ответ после возврата", 15000);
  check((await count(page, ".ask__log .bubble")) === 2, `в ленте не вопрос и ответ: ${await count(page, ".ask__log .bubble")}`);
  check(!(await page.$(".bubble--status")), "пузырь ожидания остался после ответа");
});

test("говорящие: «Определить говорящих» размечает текст без новой расшифровки (O1.3)", async (page) => {
  await openHome(page);
  await openRecord(page, "Лекция");
  check(!(await page.$("button.speaker-tag")), "у записи уже есть говорящие");
  await clickText(page, ".record-head__actions .btn", "Определить говорящих");
  await until(page, () => /Определяю/.test(document.querySelector(".record-head__actions .btn")?.textContent ?? ""), "кнопка показывает ход");
  await until(page, () => document.querySelectorAll("button.speaker-tag").length > 0, "метки говорящих", 8000);
  check(!(await page.$(".card--queue")), "запись ушла в очередь на расшифровку");
  check(!(await clickText(page, ".record-head__actions .btn", "Определить говорящих")), "кнопка осталась после разметки");
});

test("запись: своя прокрутка выключает слежение, «К текущему месту» возвращает (O1.5)", async (page) => {
  await page.setViewport({ width: 1280, height: 760 });
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.click(".seg");
  await until(page, () => document.querySelector(".seg--active"), "звучащая фраза");
  check(await page.$eval(".to-current", (b) => b.hidden), "кнопка видна, пока текст сам идёт за звуком");
  const box = await (await page.$(".transcript")).boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel({ deltaY: 2000 });
  await until(page, () => !document.querySelector(".to-current").hidden, "кнопка «К текущему месту»");
  await until(page, () => document.querySelector(".transcript").scrollTop > 200, "текст прокрутился");
  const hasSolidAccent = await page.$eval(".to-current", (button) => {
    const style = getComputedStyle(button);
    const ctx = document.createElement("canvas").getContext("2d");
    const rgba = (fill) => {
      ctx.clearRect(0, 0, 1, 1);
      ctx.fillStyle = fill;
      ctx.fillRect(0, 0, 1, 1);
      return Array.from(ctx.getImageData(0, 0, 1, 1).data);
    };
    const actual = rgba(style.backgroundColor);
    const accent = rgba(style.getPropertyValue("--accent-fill").trim());
    return style.opacity === "1" && actual[3] === 255 && actual.every((value, i) => value === accent[i]);
  });
  check(hasSolidAccent, "фон кнопки должен быть непрозрачным и фирменного цвета");
  const scrolled = await page.$eval(".transcript", (t) => t.scrollTop);

  // Фразы сменяются, но текст остаётся там, куда его прокрутили.
  await sleep(3000);
  check((await page.$eval(".transcript", (t) => t.scrollTop)) >= scrolled - 2, "слежение вернуло текст к звучащей фразе");
  await page.click(".to-current");
  await until(page, () => {
    const row = document.querySelector(".seg--active");
    const t = document.querySelector(".transcript").getBoundingClientRect();
    const r = row?.getBoundingClientRect();
    return r && r.top >= t.top && r.bottom <= t.bottom && document.querySelector(".to-current").hidden;
  }, "звучащая фраза снова на виду");
});

test("список: файл, добавленный с экрана записи, не уводит на главную (O1.6)", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  const [chooser] = await Promise.all([page.waitForFileChooser(), clickText(page, ".sidebar__add .btn", "Добавить запись")]);
  await chooser.accept([fileURLToPath(import.meta.url)]);
  await until(page, () => /добавлена в\sочередь/.test(document.querySelector(".notice")?.textContent ?? ""), "уведомление о добавлении");
  check(await page.$(".transcript"), "экран записи сменился");
  check(!(await page.$(".drop")), "открылась главная");
});

test("говорящие: после переименования с клавиатуры фокус на метке (O1.7)", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.click("button.speaker-tag");
  await clickText(page, ".menu__item", "Переименовать");
  await page.waitForSelector(".speaker-tag__input");
  await page.keyboard.type("Вера");
  await page.keyboard.press("Enter");
  await until(page, () => document.activeElement?.matches("button.speaker-tag") && document.activeElement.textContent.trim() === "Вера", "фокус на переименованной метке");
  check(!(await page.$(".menu")), "Enter открыл меню метки");
});

test("настройки: «Устройство» отмечает выбор, тема не сбрасывает фокус (O1.9)", async (page) => {
  await openSettings(page);
  await clickText(page, ".segmented button", "Процессор");
  check(await page.evaluate(() => [...document.querySelectorAll(".segmented button")].find((b) => b.textContent === "Процессор").getAttribute("aria-pressed") === "true"), "выбор устройства не отмечен");
  const theme = await page.evaluateHandle(() => [...document.querySelectorAll(".segmented button")].find((b) => b.textContent === "Тёмная"));
  await theme.click();
  check(await page.evaluate((b) => b.isConnected && document.activeElement === b && b.getAttribute("aria-pressed") === "true", theme), "кнопка темы пересоздана или потеряла фокус");
});

test("окно: своя шапка с кнопками, приложение помещается под ней (O4.7)", async (page) => {
  await openHome(page);
  const labels = await page.$$eval(".titlebar__btn", (els) => els.map((e) => e.getAttribute("aria-label")));
  check(JSON.stringify(labels) === JSON.stringify(["Свернуть", "Развернуть", "Закрыть"]), `кнопки шапки: ${labels}`);
  check(await page.$eval(".titlebar", (e) => e.hasAttribute("data-tauri-drag-region")), "шапка не перетаскивает окно");
  const fit = await page.evaluate(() => ({ bar: document.querySelector(".titlebar").getBoundingClientRect().height, shell: document.querySelector(".shell").getBoundingClientRect().bottom, h: innerHeight, scroll: document.scrollingElement.scrollHeight }));
  check(fit.bar === 32 && Math.round(fit.shell) === fit.h && fit.scroll <= fit.h, `раскладка под шапкой: ${JSON.stringify(fit)}`);
  // В браузере окна нет: кнопки ничего не делают и не ломают страницу.
  for (const b of await page.$$(".titlebar__btn")) await b.click();
  check(await page.$(".drop"), "после кнопок шапки страница пропала");
});

test("правая кнопка: системного меню нет на пустом месте, в поле ввода и на выделении есть (O4.8)", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  const prevented = (selector) => page.$eval(selector, (el) => {
    const e = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    el.dispatchEvent(e);
    return e.defaultPrevented;
  });
  check(await prevented(".main"), "на пустом месте открывается системное меню");
  check(await prevented(".titlebar"), "на шапке окна открывается системное меню");
  check(!(await prevented(".ask__form input")), "в поле ввода нет меню «Вставить»");
  await page.evaluate(() => getSelection().selectAllChildren(document.querySelector(".record-title")));
  check(!(await prevented(".record-title")), "на выделенном тексте нет меню «Копировать»");
  await page.evaluate(() => getSelection().removeAllRanges());
  // Своё меню реплики по-прежнему открывается.
  await (await page.$(".seg")).click({ button: "right" });
  await until(page, () => document.querySelector(".menu__title")?.textContent.includes("Кто сказал"), "меню реплики");
});

test("полосы прокрутки: тонкие, без стрелок (O4.6)", async (page) => {
  // Безголовый Chrome прячет полосы прокрутки, поэтому ширину не измерить: проверяем, что правила на месте
  // и что стандартные scrollbar-width и scrollbar-color их не отключают.
  await openHome(page);
  const rules = await page.evaluate(() => {
    const all = [...document.styleSheets].flatMap((s) => [...s.cssRules]);
    const sel = (text) => all.find((r) => r.selectorText === text);
    return {
      bar: sel("::-webkit-scrollbar")?.style.width,
      button: sel("::-webkit-scrollbar-button")?.style.display,
      standard: [".main", ".sidebar__list"].some((s) => {
        const css = getComputedStyle(document.querySelector(s));
        return css.scrollbarWidth !== "auto" || css.scrollbarColor !== "auto";
      }),
    };
  });
  check(rules.bar === "10px" && rules.button === "none" && !rules.standard, `правила полос прокрутки: ${JSON.stringify(rules)}`);
});

test("запись: поиск по тексту подсвечивает, считает, переходит и очищается", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.keyboard.down("Control");
  await page.keyboard.press("f");
  await page.keyboard.up("Control");
  check(await page.$eval(".tsearch__input", (i) => document.activeElement === i), "Ctrl+F не открыл поле поиска");
  await page.keyboard.type("релиз");
  await until(page, () => document.querySelectorAll(".seg mark").length >= 2, "подсвеченные совпадения");
  const first = await text(page, ".tsearch__count");
  check(/^1 из \d+$/.test(first), `счётчик: ${first}`);
  await page.keyboard.press("Enter");
  check(/^2 из \d+$/.test(await text(page, ".tsearch__count")), "Enter не перешёл к следующему");
  await page.keyboard.down("Shift");
  await page.keyboard.press("Enter");
  await page.keyboard.up("Shift");
  check(/^1 из \d+$/.test(await text(page, ".tsearch__count")), "Shift+Enter не вернулся назад");
  await page.keyboard.press("Escape");
  await until(page, () => document.querySelectorAll(".seg mark").length === 0, "снятие подсветки по Esc");
});

test("запись: «Сохранить» открывает список форматов и сохраняет файл", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await clickText(page, ".record-head .btn", "Сохранить");
  await until(page, () => document.querySelectorAll(".menu__item").length === 2, "меню форматов");
  const items = await page.$$eval(".menu__item", (els) => els.map((e) => e.textContent));
  check(items[0].startsWith("Текст") && items[1].startsWith("Субтитры"), `пункты меню: ${items}`);
  await page.click(".menu__item");
  await until(page, () => /Сохранено/.test(document.querySelector(".notice")?.textContent ?? ""), "уведомление о сохранении");
});

test("запись: удаление требует подтверждения, Esc отменяет", async (page) => {
  await openHome(page);
  const before = await count(page, ".item");
  await openRecord(page, "Совещание");
  await page.click('.record-head [aria-label="Удалить запись"]');
  await page.waitForSelector(".modal__box");
  await page.keyboard.press("Escape");
  await until(page, () => !document.querySelector(".modal"), "закрытие окна по Esc");
  check((await count(page, ".item")) === before, "запись удалилась без подтверждения");
  await page.click('.record-head [aria-label="Удалить запись"]');
  await page.waitForSelector(".modal__box");
  await clickText(page, ".modal__actions .btn", "Удалить");
  await until(page, (n) => document.querySelectorAll(".item").length === n - 1, "запись исчезла из списка", 8000, before);
});

// ---------- вопросы ----------

test("вопросы: этапы ответа, остановка возвращает вопрос, повтор доходит до ответа", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.type(".ask__form input", "Что решили по бюджету?");
  await page.keyboard.press("Enter");
  await until(page, () => /Ищу в\sзаписи/.test(document.querySelector(".bubble--status")?.textContent ?? ""), "этап «Ищу в записи»");
  await until(page, () => /Запускаю модель/.test(document.querySelector(".bubble--status")?.textContent ?? ""), "этап «Запускаю модель»");
  await clickText(page, ".bubble--status .btn", "Остановить");
  await until(page, () => !document.querySelector(".bubble--status"), "исчезновение статуса после остановки");
  check((await page.$eval(".ask__form input", (i) => i.value)) === "Что решили по бюджету?", "вопрос не вернулся в поле");
  check((await count(page, ".ask__log .bubble")) === 0, "вопрос остался в истории");
  await page.keyboard.press("Enter");
  await until(page, () => document.querySelectorAll(".ask__log .bubble--bot .hit").length >= 1, "ответ с отрезками", 15000);
});

test("вопросы: история переживает перезагрузку, очистка спрашивает подтверждение", async (page) => {
  await openHome(page);
  await openRecord(page, "Совещание");
  await page.type(".ask__form input", "Что решили по бюджету?");
  await page.keyboard.press("Enter");
  await until(page, () => document.querySelectorAll(".ask__log .bubble--bot .hit").length >= 1, "ответ", 15000);
  await page.reload({ waitUntil: "networkidle0" });
  await page.waitForSelector(".setup-row");
  await clickText(page, ".setup-actions .btn", "Пропустить");
  await page.waitForSelector(".drop");
  await openRecord(page, "Совещание");
  await until(page, () => document.querySelectorAll(".ask__log .bubble").length >= 2, "история после перезагрузки");
  await page.click(".ask__head .btn");
  await page.waitForSelector(".modal__box");
  await clickText(page, ".modal__actions .btn", "Очистить");
  await until(page, () => document.querySelectorAll(".ask__log .bubble").length === 0, "пустая история после очистки");
});

test("кот: нажатия выпускают значки, частые нажатия добавляют новые", async (page) => {
  await page.emulateMediaFeatures([{ name: "prefers-reduced-motion", value: "no-preference" }]);
  await openHome(page);
  await page.click(".brand-cat");
  await until(page, () => document.querySelectorAll(".purr-bit").length === 1, "значок после первого нажатия");
  for (let i = 0; i < 3; i++) await page.click(".brand-cat");
  await until(page, () => document.querySelectorAll(".purr-bit").length > 3, "больше значков при частых нажатиях");
  await until(page, () => document.querySelectorAll(".purr-bit").length === 0, "значки убираются после анимации", 4000);
});

// ---------- настройки ----------

async function openSettings(page) {
  await openHome(page);
  await page.click(".sidebar__head .btn--icon");
  await page.waitForSelector(".settings .group");
  await until(page, () => document.querySelectorAll(".settings .dropdown").length >= 3, "раскрытые настройки");
}

test("настройки: тема переключается, запоминается и возвращается к системной", async (page) => {
  await openSettings(page);
  await clickText(page, ".segmented button", "Тёмная");
  check((await page.evaluate(() => document.documentElement.getAttribute("data-color-scheme"))) === "dark", "тёмная тема не применилась");
  // Без параметра ?theme=: он перекрывает сохранённый выбор.
  await page.goto(base, { waitUntil: "networkidle0" });
  check((await page.evaluate(() => document.documentElement.getAttribute("data-color-scheme"))) === "dark", "тема не запомнилась");
  await page.waitForSelector(".setup-row");
  await clickText(page, ".setup-actions .btn", "Пропустить");
  await page.click(".sidebar__head .btn--icon");
  await page.waitForSelector(".settings .group");
  await clickText(page, ".segmented button", "Как в системе");
  check((await page.evaluate(() => document.documentElement.hasAttribute("data-color-scheme"))) === false, "режим «как в системе» не снял атрибут");
});

test("настройки: список выбирается с клавиатуры и сохраняется", async (page) => {
  await openSettings(page);
  const dd = (await page.$$(".settings .dropdown"))[0];
  await dd.focus();
  await page.keyboard.press("ArrowDown");
  await page.waitForSelector(".menu");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await until(page, () => document.querySelector(".saved--show") !== null, "отметка «Сохранено»");
  await until(page, () => document.querySelector(".settings .dropdown__text")?.textContent === "Английский", "выбранный язык в списке");
});

test("настройки: диагностика — подробный журнал сохраняется, отключённая видеокарта включается снова", async (page) => {
  await page.goto(`${base}?theme=light&gpu-blocked`, { waitUntil: "networkidle0" });
  await page.waitForSelector(".setup-row");
  await clickText(page, ".setup-actions .btn", "Пропустить");
  await page.click(".sidebar__head .btn--icon");
  await page.waitForSelector(".settings .group");
  await until(page, () => [...document.querySelectorAll(".settings .strong")].some((e) => e.textContent === "Видеокарта отключена"), "строка про отключённую видеокарту");
  await page.click(".settings .row button.switch[aria-label=\"Подробный журнал\"]");
  await until(page, () => document.querySelector(".saved--show") !== null, "отметка «Сохранено»");
  await until(page, () => document.querySelector(".switch[aria-label=\"Подробный журнал\"]")?.getAttribute("aria-checked") === "true", "включённый подробный журнал");
  check(await clickText(page, ".settings .btn", "Включить снова"), "нет кнопки «Включить снова»");
  await until(page, () => ![...document.querySelectorAll(".settings .strong")].some((e) => e.textContent === "Видеокарта отключена"), "пропавшая строка после включения");
  check(await clickText(page, ".settings .btn", "Скопировать"), "нет кнопки «Скопировать» отчёт");
});

test("настройки: модели Whisper скачиваются кнопкой в строке или все сразу", async (page) => {
  await openSettings(page);
  await until(page, () => document.querySelectorAll(".model").length === 3, "три модели в списке");
  await until(page, () => /не скачана/.test(document.querySelector(".models__warn")?.textContent ?? ""), "предупреждение про нескачанную модель");
  check((await count(page, ".model .check")) === 0, "чекбоксов быть не должно");
  check((await count(page, ".model .model__dl")) === 3, "у каждой нескачанной модели кнопка скачивания");
  await until(page, () => /Скачать всё/.test(document.querySelector(".models__action .btn")?.textContent ?? ""), "кнопка «Скачать всё»");
  // Одна модель: кнопка в строке, во время скачивания вместо неё кольцо с отменой.
  await page.click('.model__dl[aria-label="Скачать модель Large v3"]');
  await until(page, () => document.querySelector(".model--active .model__ring") !== null, "кольцо хода скачивания в строке", 8000);
  check(!/null/.test(await page.$eval(".models", (e) => e.textContent)), "в блоке моделей лишний текст null");
  await until(page, () => document.querySelectorAll(".model .chip--green").length === 1, "модель скачана", 40000);
  // Остальные скачиваются одной кнопкой.
  await clickText(page, ".models__action .btn", "Скачать всё");
  await until(page, () => document.querySelectorAll(".model .chip--green").length === 3, "все модели скачаны", 40000);
  await until(page, () => !document.querySelector(".models__warn") && !document.querySelector(".models__action .btn"), "кнопка «Скачать всё» исчезла");
  check((await count(page, ".model .model__dl")) === 0, "у скачанных моделей нет кнопки скачивания");
});

test("подготовка: модели Whisper предлагаются по отдельности, отмечена только выбранная", async (page) => {
  await page.goto(`${base}?theme=light`, { waitUntil: "networkidle0" });
  await page.waitForSelector(".setup-row");
  const rows = await page.$$eval(".setup-row", (els) => els.map((e) => [e.querySelector(".setup-row__title").textContent, e.querySelector(".check").checked]));
  const whisper = rows.filter(([t]) => t.includes("Whisper"));
  check(whisper.length === 3, `строк Whisper: ${whisper.length}`);
  check(whisper[0][0].includes("small") && whisper[0][1] && !whisper[1][1] && !whisper[2][1], `отметки: ${JSON.stringify(whisper)}`);
});

test("настройки: хранилище — удаление модели с подтверждением", async (page) => {
  await openSettings(page);
  await until(page, () => [...document.querySelectorAll(".row")].some((r) => r.textContent.includes("Whisper medium")), "строка модели в хранилище");
  const row = await page.evaluateHandle(() => [...document.querySelectorAll(".row")].find((r) => r.textContent.includes("Whisper medium")));
  await (await row.$(".btn--icon")).click();
  await page.waitForSelector(".modal__box");
  await clickText(page, ".modal__actions .btn", "Удалить");
  await until(page, () => ![...document.querySelectorAll(".row")].some((r) => r.textContent.includes("Whisper medium")), "модель исчезла из списка");
});

// ---------- запуск ----------

const app = await startApp();
base = app.base;
let failed = 0;

// UI_ONLY=часть_названия прогоняет только подходящие сценарии (для отладки одного).
const only = process.env.UI_ONLY;
for (const t of tests.filter((x) => !only || x.name.includes(only))) {
  const context = await app.browser.createBrowserContext();
  const page = await context.newPage();
  await page.setViewport({ width: 1400, height: 900 });
  await page.emulateMediaFeatures([{ name: "prefers-reduced-motion", value: "reduce" }]);
  const errors = [];
  page.on("pageerror", (e) => errors.push(`ошибка страницы: ${e.message}`));
  page.on("console", (m) => m.type() === "error" && errors.push(`консоль: ${m.text()}`));
  try {
    await t.fn(page);
    check(errors.length === 0, errors.join("; "));
    console.log(`  ok   ${t.name}`);
  } catch (e) {
    failed += 1;
    console.log(`  FAIL ${t.name}\n         ${e.message}`);
  }
  await context.close();
}

await app.close();
console.log(failed ? `\nУпало сценариев: ${failed} из ${tests.length}` : `\nВсе сценарии прошли: ${tests.length}`);
process.exit(failed ? 1 : 0);
