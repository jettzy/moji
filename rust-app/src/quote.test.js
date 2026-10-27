// Тесты цитаты из выделенного текста.

import { test } from "node:test";
import assert from "node:assert/strict";
import { buildQuote, QUOTE_MAX } from "./quote.js";

test("куски реплик склеиваются через пробел, лишние пробелы и переносы уходят", () => {
  assert.equal(buildQuote(["Сроки релиза,\n  бюджет", " на тестирование "]), "Сроки релиза, бюджет на тестирование");
});

test("пустые куски и пустое выделение дают пустую цитату", () => {
  assert.equal(buildQuote([]), "");
  assert.equal(buildQuote(["  ", "\n"]), "");
});

test("кавычки-ёлочки из цитаты убираются", () => {
  assert.equal(buildQuote(["Проект «Север» готов"]), "Проект Север готов");
});

test("короткая цитата не меняется", () => {
  const text = "Мобильный клиент задерживается";
  assert.equal(buildQuote([text]), text);
});

test("длинная цитата обрезается по слову и заканчивается многоточием", () => {
  const long = "слово ".repeat(100);
  const out = buildQuote([long]);
  assert.ok(out.endsWith("…"));
  assert.ok(out.length <= QUOTE_MAX + 1);
  assert.ok(!out.slice(0, -1).endsWith(" "));
  assert.ok(out.slice(0, -1).split(" ").every((w) => w === "слово"), "слово разрезано посередине");
});

test("без пробелов обрезается по длине, лишняя пунктуация перед многоточием уходит", () => {
  assert.equal(buildQuote(["а".repeat(50)], 10), `${"а".repeat(10)}…`);
  assert.equal(buildQuote(["Да, нет, возможно, потом."], 10), "Да, нет…");
});
