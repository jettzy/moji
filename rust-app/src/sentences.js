// Склейка сегментов whisper в целые предложения. Whisper режет речь по паузам, а не по
// смыслу, поэтому предложение часто разорвано на два-три сегмента.

const SENTENCE_END = /[.!?…]["»”')\]]*$/u;
/** Предложение не склеивается дольше этого по времени и по длине, чтобы не получить стену текста. */
const MAX_MS = 30_000;
const MAX_CHARS = 450;

/** Убирает ведущее тире реплики («- Да») и лишние пробелы. */
function clean(text) {
  return text.replace(/^[\s\-–—]+/u, "").replace(/\s+/gu, " ").trim();
}

/**
 * Возвращает группы { start_ms, end_ms, speaker, text }. Новая группа начинается
 * с нового говорящего и после конца предложения.
 */
export function groupSentences(segments) {
  const groups = [];
  let cur = null;
  for (const seg of segments) {
    const text = clean(seg.text);
    if (!text) continue;
    const speaker = seg.speaker ?? null;
    const canJoin =
      cur &&
      cur.speaker === speaker &&
      !SENTENCE_END.test(cur.text) &&
      seg.end_ms - cur.start_ms <= MAX_MS &&
      cur.text.length + text.length < MAX_CHARS;
    if (canJoin) {
      cur.text = `${cur.text} ${text}`;
      cur.end_ms = seg.end_ms;
    } else {
      cur = { start_ms: seg.start_ms, end_ms: seg.end_ms, speaker, text };
      groups.push(cur);
    }
  }
  return groups;
}
