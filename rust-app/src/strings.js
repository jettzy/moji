// Все тексты интерфейса в одном месте. Правила: PLAN M8–M14, скилл sasha.
// Типографика (неразрывные пробелы после коротких слов, тире) применяется автоматически:
// пишите обычные пробелы.

/**
 * Типографика интерфейсного текста: неразрывный пробел после однобуквенных предлогов и союзов
 * и перед тире; финальная точка убирается, если в тексте не больше двух предложений.
 */
export function typo(text) {
  let out = String(text)
    .replace(/(?<=^|[\s(«])([вксуоаиВКСУОАИ])\s+/gu, "$1\u00a0")
    .replace(/\s+—\s/gu, " — ");
  const sentences = out.split(/[.!?…]+\s+/u).length;
  if (out.endsWith(".") && !out.endsWith("..") && sentences <= 2) out = out.slice(0, -1);
  return out;
}

function deep(value) {
  if (typeof value === "string") return typo(value);
  if (typeof value === "function") return (...args) => typo(value(...args));
  if (Array.isArray(value)) return value.map(deep);
  if (value && typeof value === "object") return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, deep(v)]));
  return value;
}

/** Склонение по числу: plural(5, "запись", "записи", "записей"). */
export function plural(n, one, few, many) {
  const m10 = n % 10;
  const m100 = n % 100;
  if (m10 === 1 && m100 !== 11) return one;
  if (m10 >= 2 && m10 <= 4 && (m100 < 12 || m100 > 14)) return few;
  return many;
}

export const T = deep({
  app: "Расшифровка",

  nav: {
    addRecord: "Добавить запись",
    settings: "Настройки",
    purr: "Погладить кота",
    inProgress: "В работе",
    records: "Записи",
    noRecords: "Здесь появятся ваши записи.",
    searchPlaceholder: "Поиск по названиям",
    searchLabel: "Поиск по названиям записей",
    searchClear: "Очистить поиск",
    noResults: (query) => `Среди названий нет «${query}».`,
  },

  status: {
    queued: "В очереди",
    processing: "Обрабатывается",
    done: "Готово",
    error: "Ошибка",
    interrupted: "Прервано",
  },

  stage: {
    decoding: "Читаю звук",
    transcribing: "Расшифровываю",
    diarizing: "Определяю говорящих",
    saving: "Сохраняю",
  },

  device: { gpu: "Видеокарта", cpu: "Процессор" },

  home: {
    title: "Загрузите запись",
    privacy: "Расшифровка идёт на вашем компьютере. Файл никуда не отправляется.",
    dropMain: "Выберите файл",
    dropHint: "или перетащите его сюда",
    formats: "MP3, WAV, M4A, AAC, OGG, FLAC, MP4, MKV, WEBM",
    queueTitle: "В работе",
    queueCount: (n) => `${n} ${plural(n, "запись", "записи", "записей")}`,
    waiting: "Ждёт своей очереди",
    starting: "Запускаю",
  },

  queue: {
    stop: "Остановить",
    remove: "Убрать из очереди",
  },

  record: {
    loading: "Загружаю запись…",
    copy: "Копировать текст",
    save: "Сохранить",
    saveTxt: "Текст",
    saveTxtHint: "TXT, с говорящими и временем",
    saveSrt: "Субтитры",
    saveSrtHint: "SRT",
    remove: "Удалить запись",
    rename: "Переименовать",
    renameLabel: "Название записи",
    detectSpeakers: "Определить говорящих",
    detectSpeakersHint: "Запись обработается заново, это займёт столько же времени, сколько расшифровка.",
    speakersCount: (n) => `Говорящих: ${n}`,
    textTitle: "Текст",
    searchPlaceholder: "Найти в тексте",
    searchLabel: "Поиск по тексту расшифровки",
    searchPrev: "Предыдущее совпадение",
    searchNext: "Следующее совпадение",
    searchCount: (i, n) => `${i} из ${n}`,
    searchNone: "Не найдено",
    searchClear: "Очистить поиск",
    toTop: "Наверх",
    speed: "Скорость воспроизведения",
    speedOption: (rate) => `${String(rate).replace(".", ",")}×`,
    renameSpeaker: "Нажмите, чтобы переименовать",
    speakerName: (name) => `Имя: ${name}`,
    failedTitle: "Не удалось расшифровать",
    failedUnknown: "Причина неизвестна. Запустите обработку ещё раз.",
    interruptedTitle: "Обработку прервали",
    interruptedText: "Запись не успела обработаться. Запустите её ещё раз.",
    retry: "Повторить",
    position: "Позиция в записи",
    play: "Воспроизвести",
    pause: "Пауза",
    copied: "Текст скопирован.",
    savedTo: (path) => `Сохранено: ${path}`,
    clipSaved: (path) => `Отрезок сохранён: ${path}`,
  },

  ask: {
    title: "Вопросы по записи",
    label: "Вопрос по записи",
    placeholder: "Задайте вопрос по записи",
    send: "Задать вопрос",
    searching: "Ищу ответ",
    stage: {
      searching: "Ищу в записи",
      starting_model: "Запускаю модель",
      reading: "Читаю запись",
      answering: "Пишу ответ",
    },
    readingPart: (i, n) => `Читаю запись · часть ${i} из ${n}`,
    remaining: (min) => `осталось около ${min} мин`,
    longHint: "Длинная запись читается по частям, это может занять несколько минут.",
    stop: "Остановить",
    stopped: "Ответ остановлен. Вопрос вернулся в поле, его можно изменить.",
    empty:
      "Спросите о конкретном («Что говорили про сроки?») или обо всей записи («О чём она?», «Какие решения приняли?»). В ответе будут отрезки, которые можно прослушать.",
    hitsFound: "Где это звучит",
    hitsGeneral: "Основные моменты",
    listen: "Прослушать",
    clip: "Вырезать отрезок",
    clipHint: "Сохранить отрезок в mp3",
    clear: "Очистить историю",
    clearTitle: "Очистить историю вопросов?",
    clearText: "Вопросы и ответы по этой записи будут удалены. Расшифровка останется.",
    clearConfirm: "Очистить",
  },

  confirmDelete: {
    title: "Удалить запись?",
    text: (name) => `«${name}» и её расшифровка будут удалены с компьютера. Вернуть их нельзя.`,
    confirm: "Удалить",
    cancel: "Отмена",
  },

  settings: {
    title: "Настройки",
    loading: "Загружаю настройки…",
    saved: "Сохранено",
    groups: {
      look: "Оформление",
      transcribe: "Расшифровка",
      speakers: "Говорящие",
      ask: "Вопросы по записи",
      about: "О программе",
      storage: "Хранилище",
      models: "Модели и компоненты",
    },
    theme: {
      label: "Тема",
      hint: "Светлая, тёмная или как в Windows",
      system: "Как в системе",
      light: "Светлая",
      dark: "Тёмная",
    },
    device: {
      label: "Устройство",
      hint: "На чём выполнять расшифровку и ответы на вопросы",
      auto: "Авто",
      gpu: "Видеокарта",
      cpu: "Процессор",
    },
    whisper: {
      label: "Модель Whisper",
      hint: "Применяется к новым записям",
      options: {
        small: ["Small", "около 0,5 ГБ, быстро, хватает для чёткой речи"],
        medium: ["Medium", "около 1,5 ГБ, точнее на шуме и акцентах"],
        "large-v3": ["Large v3", "около 3 ГБ, самая точная, нужна видеокарта"],
      },
    },
    language: {
      label: "Язык записи",
      ru: "Русский",
      en: "Английский",
      auto: "Определить автоматически",
    },
    diarize: {
      label: "Определять говорящих",
      hint: "Подписывает реплики по голосам. Обработка занимает немного дольше",
    },
    speakersCount: {
      label: "Число говорящих",
      hint: "Если число известно точно, укажите его: результат будет точнее",
      auto: "Определить автоматически",
    },
    threshold: {
      label: "Строгость различения",
      hint: "Чем выше значение, тем реже голоса сливаются, но один человек может разделиться на двух",
    },
    llm: {
      label: "Языковая модель",
      hint: "Пишет ответы по найденным фразам. Скачивается при первом вопросе",
      ollama: (name) => `Ollama: ${name}`,
      file: (name) => `Файл: ${name}`,
      fileOption: "Свой файл GGUF…",
      fileOptionHint: "Любая модель в формате GGUF с этого компьютера",
      fileHint: "Свой файл. Если модель не запустится, выберите другую.",
      notDownloaded: "Не скачана: скачать можно в разделе «Модели и компоненты».",
      fileDialogTitle: "Модель GGUF",
    },
    privacy: {
      label: "Ваши данные",
      hint: "Записи, расшифровки и вопросы остаются на этом компьютере. Из сети скачиваются только модели и библиотеки",
      chip: "Всё локально",
    },
    licenses: { label: "Сторонние лицензии", hint: "Компоненты, на которых работает программа", open: "Открыть" },
    components: { label: "Скачивание и проверка", hint: "Что уже установлено и что ещё можно скачать", open: "Открыть" },
  },

  setup: {
    title: "Подготовка к работе",
    subtitle: "Всё скачивается один раз и потом работает без интернета. Записи остаются на этом компьютере.",
    required: "Нужно для работы",
    installed: "Установлено",
    present: "Уже на компьютере",
    llmChoice: "Языковая модель",
    llmOption: (title, size) => `${title} · ${size}`,
    llmHave: "уже есть",
    noFfmpeg:
      "Не найден ffmpeg, поэтому звук прочитать нельзя. Переустановите приложение или положите ffmpeg.exe в папку с программой и запустите приложение снова.",
    downloadFailed: "Не удалось скачать. Проверьте подключение к интернету.",
    resume: "Нажмите «Скачать»: загрузка продолжится с места обрыва.",
    cancelled: "Скачивание остановлено. Продолжится с того же места.",
    retrying: (attempt, attempts, wait) => `Связь прервалась, пробую снова через ${wait} с (попытка ${attempt} из ${attempts}). Скачанное сохранено.`,
    stalled: (seconds) => `Данные не приходят уже ${seconds} с. Жду ответа сервера, скачивание продолжится само.`,
    downloading: "Скачиваю…",
    progress: (done, total, percent) => `${done} из ${total} · ${percent}%`,
    installing: "Идёт скачивание. Окно можно не закрывать, остановить можно в любой момент.",
    selected: (n, size) => `Выбрано: ${n} · ${size}`,
    needRequired: "Отметьте распознавание речи: без него записи не расшифровать.",
    allInstalled: "Всё нужное установлено.",
    download: "Скачать",
    stop: "Остановить",
    skip: "Пропустить",
    later: "Позже",
    done: "Готово",
  },

  files: {
    defaultName: "расшифровка",
    saveTxt: "Текст",
    saveSrt: "Субтитры",
    clipMp3: "Звук MP3",
    clipWav: "Звук WAV",
    mediaFilter: "Аудио и видео",
    pickUnavailable: "Диалог выбора файла сейчас недоступен. Перетащите файл в окно.",
    saveUnavailable: "Диалог сохранения сейчас недоступен.",
    uploadFailed: (names) => `Не удалось добавить: ${names}.`,
    uploadedMany: (n) => `Добавлено записей: ${n}.`,
  },

  storage: {
    total: "Занято на диске",
    free: (size) => `Свободно на диске: ${size}`,
    groups: { records: "Записи", models: "Модели", engine: "Движок и библиотеки" },
    inUse: "Используется",
    delete: "Удалить",
    deleteTitle: (name) => `Удалить «${name}»?`,
    deleteText: (size) => `Освободится ${size}. При необходимости её можно скачать снова в разделе «Модели и компоненты».`,
    deleteInUse: (size) => `Она сейчас выбрана или используется. Освободится ${size}, а чтобы пользоваться ею снова, её придётся скачать заново.`,
    deleted: (name, size) => `Удалено: ${name}. Освобождено ${size}.`,
    folder: "Папка данных",
    envOverride: "Папку задаёт переменная окружения TRANSCRIBE_DATA_DIR, из приложения её не сменить.",
    change: "Изменить…",
    reset: "Вернуть по умолчанию",
    moveConfirmTitle: "Перенести данные?",
    moveConfirmText: (dest, size) => `Записи, модели и настройки (${size}) будут скопированы в «${dest}», а затем удалены из старой папки. Приложение перезапустится. Это может занять несколько минут.`,
    moveConfirm: "Перенести",
    resetTitle: "Вернуть данные в папку по умолчанию?",
    resetText: (dir, size) => `Записи, модели и настройки (${size}) будут перенесены в «${dir}». Приложение перезапустится.`,
    moveTitle: "Перенос данных",
    moving: "Копирую…",
    progress: (done, total, percent) => `${done} из ${total} · ${percent}%`,
    cancel: "Отменить",
    restarting: "Данные перенесены. Перезапускаю приложение…",
    leftovers: (list) => `Часть старых файлов удалить не удалось, удалите их вручную: ${list}.`,
  },

  common: { close: "Закрыть" },
});
