// Проверка поведения интерфейса в настоящем браузере (PLAN L13). Запуск: npm run test:ui.
// Поднимает Vite с заглушкой бэкенда (`src/mock.js`), открывает Chrome или Edge, который уже стоит
// на компьютере, и прогоняет сценарии. Каждый сценарий идёт в своём чистом профиле браузера.
// Ошибка в консоли страницы тоже считается провалом. Код выхода 1, если что-то упало.

import { clickText, sleep, startApp } from "./lib/harness.mjs";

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
});

test("вопросы: после ответа видно начало ответа, а не его конец", async (page) => {
  await page.setViewport({ width: 1180, height: 760 });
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

test("настройки: несколько моделей Whisper отмечаются и скачиваются прямо в настройках", async (page) => {
  await openSettings(page);
  await until(page, () => document.querySelectorAll(".model").length === 3, "три модели в списке");
  // Выбранная small не скачана: она отмечена сама, и есть предупреждение.
  await until(page, () => /не скачана/.test(document.querySelector(".models__warn")?.textContent ?? ""), "предупреждение про нескачанную модель");
  const marked = () => page.$$eval(".model .check", (els) => els.map((e) => e.checked));
  check(JSON.stringify(await marked()) === "[true,false,false]", `отмечено: ${await marked()}`);
  // Отмечаем вторую модель: кнопка показывает число и общий размер.
  await page.click('.model .check[aria-label="Скачать модель Large v3"]');
  await until(page, () => /Скачать 2\sмодели/.test(document.querySelector(".models__footer .btn--primary")?.textContent ?? ""), "кнопка «Скачать 2 модели»");
  // Выбор другой модели сохраняется и отмечает её для скачивания.
  await page.click('.model__pick[aria-checked="false"]');
  await until(page, () => document.querySelector(".saved--show") !== null, "отметка «Сохранено»");
  await until(page, () => /Скачать 3\sмодели/.test(document.querySelector(".models__footer .btn--primary")?.textContent ?? ""), "выбранная модель добавилась к скачиванию");
  // Снимаем одну отметку и скачиваем две.
  await page.click('.model .check[aria-label="Скачать модель Large v3"]');
  await clickText(page, ".models__footer .btn", "Скачать");
  await until(page, () => document.querySelector(".model--active .progress") !== null, "ход скачивания в строке модели", 8000);
  await until(page, () => document.querySelectorAll(".model .chip--green").length === 2, "две модели скачаны", 40000);
  await until(page, () => !document.querySelector(".models__warn"), "предупреждение исчезло");
  check((await count(page, '.model .check')) === 1, "у скачанных моделей не должно быть отметки");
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

for (const t of tests) {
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
