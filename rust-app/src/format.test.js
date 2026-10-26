// Тесты форматирования времени, размеров, дат и имён говорящих.

import { test } from "node:test";
import assert from "node:assert/strict";
import { formatTime, formatDuration, formatBytes, formatDate, speakerName, speakerColor } from "./format.js";

const NBSP = "\u00a0";

test("время «м:сс» и «ч:мм:сс»", () => {
  assert.equal(formatTime(0), "0:00");
  assert.equal(formatTime(65_000), "1:05");
  assert.equal(formatTime(3_725_000), "1:02:05");
  assert.equal(formatTime(-5), "0:00", "отрицательное время не показываем");
});

test("длительность по-русски с неразрывным пробелом", () => {
  assert.equal(formatDuration(null), "");
  assert.equal(formatDuration(42), `42${NBSP}с`);
  assert.equal(formatDuration(90.4), `1${NBSP}мин`, "секунды отбрасываются");
  assert.equal(formatDuration(3725), `1${NBSP}ч 2${NBSP}мин`);
});

test("размеры: МБ целыми, ГБ с запятой", () => {
  assert.equal(formatBytes(0), `0${NBSP}МБ`);
  assert.equal(formatBytes(487_600_000), `488${NBSP}МБ`);
  assert.equal(formatBytes(10), `1${NBSP}МБ`, "меньше мегабайта округляется вверх");
  assert.equal(formatBytes(6_716_356_800), `6,7${NBSP}ГБ`);
});

test("дата: сегодня, вчера и более ранняя", () => {
  const now = Math.floor(Date.now() / 1000);
  assert.match(formatDate(now), /^сегодня, \d{2}:\d{2}$/);
  assert.match(formatDate(now - 86400), /^вчера, \d{2}:\d{2}$/);
  assert.match(formatDate(now - 86400 * 40), /^\d{1,2} [а-я]+$/);
});

test("имя говорящего: заданное или «Говорящий N»", () => {
  assert.equal(speakerName(0), "Говорящий 1");
  assert.equal(speakerName(2, ["Анна", "", ""]), "Говорящий 3");
  assert.equal(speakerName(0, ["  Анна  "]), "Анна");
});

test("цвета говорящих идут по кругу", () => {
  assert.equal(speakerColor(0), "blue");
  assert.equal(speakerColor(9), "blue");
  assert.notEqual(speakerColor(1), speakerColor(2));
});
