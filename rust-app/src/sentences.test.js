// Тесты склейки сегментов whisper в предложения для показа текста.

import { test } from "node:test";
import assert from "node:assert/strict";
import { groupSentences } from "./sentences.js";

const seg = (start_ms, end_ms, text, speaker) => ({ start_ms, end_ms, text, ...(speaker === undefined ? {} : { speaker }) });

test("обрывки склеиваются до конца предложения", () => {
  const out = groupSentences([seg(0, 2000, "Мы решили", 0), seg(2000, 4000, "перенести срок.", 0), seg(4000, 5000, "Хорошо.", 0)]);
  assert.deepEqual(out.map((g) => [g.start_ms, g.end_ms, g.text]), [[0, 4000, "Мы решили перенести срок."], [4000, 5000, "Хорошо."]]);
});

test("смена говорящего начинает новую группу", () => {
  const out = groupSentences([seg(0, 1000, "Так", 0), seg(1000, 2000, "и есть.", 1)]);
  assert.equal(out.length, 2);
  assert.equal(out[1].speaker, 1);
});

test("ведущее тире реплики и лишние пробелы убираются, пустое пропускается", () => {
  const out = groupSentences([seg(0, 1000, "  - Да,   конечно. "), seg(1000, 2000, "   ")]);
  assert.deepEqual(out.map((g) => g.text), ["Да, конечно."]);
});

test("кавычки и скобки после точки не мешают найти конец предложения", () => {
  const out = groupSentences([seg(0, 1000, "Он сказал «хорошо.»"), seg(1000, 2000, "Дальше.")]);
  assert.equal(out.length, 2);
});

test("слишком длинное предложение не склеивается бесконечно", () => {
  const out = groupSentences([seg(0, 20_000, "а"), seg(20_000, 40_000, "б")]);
  assert.equal(out.length, 2, "дольше 30 секунд — новая группа");
  const long = "я".repeat(300);
  assert.equal(groupSentences([seg(0, 1000, long), seg(1000, 2000, long)]).length, 2, "длиннее 450 знаков — новая группа");
});

test("без говорящего сегменты тоже склеиваются", () => {
  const out = groupSentences([seg(0, 1000, "Привет"), seg(1000, 2000, "мир.")]);
  assert.equal(out.length, 1);
  assert.equal(out[0].speaker, null);
});
