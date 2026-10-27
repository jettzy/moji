// Единое состояние интерфейса. Любое изменение идёт через `set`, подписчики получают
// список изменившихся ключей и перерисовывают только свою часть.

const state = {
  /** Экран: "home" | "record" | "settings". */
  view: "home",
  records: [],
  selectedId: null,
  /** Открытая запись целиком (meta и расшифровка). */
  current: null,
  /** Ход обработки по id записи: { stage, percent, device }. */
  progress: {},
  settings: null,
  /** Сообщение об ошибке для всплывающей полосы. */
  notice: null,
  /** Состояние компонентов для экрана первого запуска. */
  setup: null,
  /** Ход скачивания по id компонента: { state, done, total, error }. */
  setupProgress: {},
  /** Вопросы и ответы по id записи. */
  chats: {},
  /**
   * Вопросы, на которые готовится ответ, по id записи: { turn, question, stage, part, firstPartAt, at, long }.
   * Живёт здесь, а не в панели: после перехода на другую запись и обратно ответ не теряется.
   */
  asking: {},
  /** Строка поиска по списку записей. */
  query: "",
};

const subscribers = new Set();

export const get = () => state;

export function set(patch) {
  const keys = Object.keys(patch);
  Object.assign(state, patch);
  for (const fn of subscribers) fn(keys, state);
}

export function subscribe(fn) {
  subscribers.add(fn);
  return () => subscribers.delete(fn);
}
