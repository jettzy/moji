// Общее для скриптов проверки интерфейса: свой Vite с заглушкой бэкенда и установленный Chrome или Edge.

import { existsSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { createServer } from "vite";
import puppeteer from "puppeteer-core";

export const root = fileURLToPath(new URL("../..", import.meta.url));

export function findBrowser() {
  const candidates = [
    process.env.CHROME_PATH,
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
    "C:/Program Files/Microsoft/Edge/Application/msedge.exe",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  ];
  const found = candidates.find((p) => p && existsSync(p));
  if (!found) throw new Error("Не найден Chrome или Edge. Укажите путь в переменной CHROME_PATH.");
  return found;
}

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** Поднимает Vite на свободном порту и браузер. `close()` останавливает оба. */
export async function startApp() {
  const server = await createServer({
    root: join(root, "src"),
    configFile: join(root, "vite.config.js"),
    server: { port: 1421, strictPort: false },
    logLevel: "error",
  });
  await server.listen();
  const base = server.resolvedUrls.local[0];
  // В CI Chrome запускается без песочницы (в контейнере её нет).
  const browser = await puppeteer.launch({ executablePath: findBrowser(), headless: true, args: process.env.CI ? ["--no-sandbox"] : [] });
  return {
    base,
    browser,
    async close() {
      await browser.close();
      await server.close();
    },
  };
}

/** Нажимает первый элемент `selector`, в тексте которого есть `text`. Возвращает, нашёлся ли он. */
export const clickText = (page, selector, text) =>
  page.evaluate(
    (selector, text) => {
      // Тексты интерфейса содержат неразрывные пробелы: при поиске они равны обычным.
      const plain = (s) => s.split("\u00a0").join(" ");
      const el = [...document.querySelectorAll(selector)].find((e) => plain(e.textContent).includes(plain(text)));
      el?.click();
      return Boolean(el);
    },
    selector,
    text,
  );
