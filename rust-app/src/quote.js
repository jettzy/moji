// Цитата из выделенного текста расшифровки для вопроса.

/** Предельная длина цитаты в вопросе: длиннее в строку ввода не помещается осмысленно. */
export const QUOTE_MAX = 240;

/**
 * Собирает цитату из выделенных кусков реплик: убирает переносы и повторные пробелы, кавычки-ёлочки
 * (они ломают оформление вопроса), склеивает куски пробелом. Длинную цитату обрезает по слову и ставит «…».
 */
export function buildQuote(parts, max = QUOTE_MAX) {
  const text = parts
    .map((part) => part.replace(/[«»]/g, "").replace(/\s+/g, " ").trim())
    .filter(Boolean)
    .join(" ");
  if (text.length <= max) return text;
  const cut = text.slice(0, max);
  const space = cut.lastIndexOf(" ");
  const head = space > max * 0.6 ? cut.slice(0, space) : cut;
  return `${head.replace(/[\s,;:.\-–—]+$/, "")}…`;
}
