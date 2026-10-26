// Тесты текстов интерфейса: типографика, склонение и целостность ключей `T.*` во всём коде.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { T, typo, plural } from "./strings.js";

const NBSP = "\u00a0";

test("после однобуквенных предлогов и союзов стоит неразрывный пробел", () => {
  assert.equal(typo("Письмо в архив и в корзину"), `Письмо в${NBSP}архив и${NBSP}в${NBSP}корзину`);
  assert.equal(typo("О чём запись"), `О${NBSP}чём запись`);
  assert.equal(typo("слово вот"), "слово вот", "в середине слова пробел не трогаем");
});

test("тире отбивается неразрывным пробелом слева", () => {
  assert.equal(typo("Режим — быстрый"), `Режим${NBSP}— быстрый`);
});

test("финальная точка убирается только в коротких текстах", () => {
  assert.equal(typo("Текст скопирован."), "Текст скопирован");
  assert.equal(typo("Одно. Два."), "Одно. Два");
  assert.equal(typo("Одно. Два. Три."), "Одно. Два. Три.", "три предложения — это абзац");
  assert.equal(typo("Что дальше?"), "Что дальше?");
  assert.equal(typo("Ждём..."), "Ждём...");
});

test("склонение по числу", () => {
  const f = (n) => plural(n, "запись", "записи", "записей");
  assert.deepEqual([1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111].map(f), [
    "запись", "записи", "записи", "записей", "записей", "записей", "записей", "запись", "записи", "записей", "запись", "записей",
  ]);
  assert.equal(T.home.queueCount(21), "21 запись");
});

test("все тексты — непустые строки, шаблоны возвращают строку", () => {
  const walk = (node, path) => {
    if (typeof node === "string") return assert.ok(node.length > 0, path);
    if (typeof node === "function") {
      const out = node("а", "б", "в");
      return assert.equal(typeof out, "string", `${path}() вернул не строку`);
    }
    assert.ok(node && typeof node === "object", path);
    for (const [k, v] of Object.entries(node)) walk(v, `${path}.${k}`);
  };
  walk(T, "T");
});

test("каждый T.ключ из кода существует в strings.js", () => {
  const src = fileURLToPath(new URL(".", import.meta.url));
  const files = [];
  const scan = (dir) => {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (statSync(path).isDirectory()) {
        if (name !== "lucide" && name !== "fonts") scan(path);
      } else if (name.endsWith(".js") && !name.endsWith(".test.js") && name !== "strings.js") files.push(path);
    }
  };
  scan(src);
  assert.ok(files.length > 5);
  const missing = [];
  for (const file of files) {
    for (const m of readFileSync(file, "utf8").matchAll(/\bT((?:\.[A-Za-z_]\w*)+)/g)) {
      let node = T;
      for (const key of m[1].slice(1).split(".")) {
        node = node?.[key];
        if (node === undefined) break;
      }
      if (node === undefined) missing.push(`${file.slice(src.length)}: T${m[1]}`);
    }
  }
  assert.deepEqual(missing, []);
});
