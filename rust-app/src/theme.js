// Тема оформления: «как в системе», светлая или тёмная. Выбор хранится в браузере окна.
// Значения для `data-color-scheme` понимает primitives/colors.css; без атрибута тема следует за системой.

const KEY = "theme";
export const THEMES = ["system", "light", "dark"];

export function getTheme() {
  try {
    const saved = localStorage.getItem(KEY);
    return THEMES.includes(saved) ? saved : "system";
  } catch {
    return "system";
  }
}

export function applyTheme(theme) {
  const root = document.documentElement;
  if (theme === "light" || theme === "dark") root.setAttribute("data-color-scheme", theme);
  else root.removeAttribute("data-color-scheme");
}

export function setTheme(theme) {
  try {
    localStorage.setItem(KEY, theme);
  } catch {
    // Хранилище недоступно: тема действует до закрытия окна.
  }
  applyTheme(theme);
}

/** Применяет сохранённую тему. В режиме заглушки `?theme=dark` задаёт тему на один показ (для проверки вида). */
export function initTheme() {
  const forced = new URLSearchParams(location.search).get("theme");
  applyTheme(THEMES.includes(forced) ? forced : getTheme());
}
