# Журнал изменений

Формат: [Keep a Changelog](https://keepachangelog.com/ru/1.1.0/), версии по [SemVer](https://semver.org/lang/ru/). Правила: [VERSIONING.md](VERSIONING.md).

## [Unreleased]

### Добавлено
- Гайдлайны версионирования (`VERSIONING.md`), инструкции для агентов (`CLAUDE.md`).
- Harness по PLAN.md в `.claude/`: реестр задач, скиллы по этапам, ralph loop.
- Каркас десктопного приложения `rust-app/` (Tauri 2, шаблон Vanilla) по `PLAN.md` (PLAN A4).
- Закреплённые зависимости `rust-app/`: tauri =2.12.5, tauri-build =2.7.4, tauri-plugin-opener =2.7.2, serde =1.0.229, serde_json =1.0.154, @tauri-apps/cli 2.12.4 (PLAN A5).
- Модуль `storage` в `rust-app/src-tauri`: записи в папках, `meta.json` (`schema` = 1) с атомарной записью, список, удаление, очистка временных файлов, проверка идентификаторов; 9 тестов `cargo test` (PLAN B1).
- Миграции `meta.json`: при чтении запись приводится к текущей `schema` цепочкой миграций над сырым JSON и перезаписывается; запись более новой схемы отклоняется ошибкой. Список миграций пока пуст, `SCHEMA` растёт вместе с ним (PLAN B2).
- Каталог данных: `app_local_data_dir()` (Local AppData), переопределение переменной `TRANSCRIBE_DATA_DIR`; при старте хранилище открывается и чистятся `*.tmp`. Пути `models/` и `app.log` в `Storage` (PLAN B3).
- Тесты `storage` дополнены: миграция файла на диске, круговой обмен полей `meta.json`, пути (PLAN B4).
- Модуль `audio`: `decode` через внешний ffmpeg в 16 кГц моно `f32`, тайм-аут, сообщение об ошибке из stderr (PLAN C1).
- `audio::clip`: вырезка отрезка в wav или mp3 для прослушивания и скачивания (PLAN C2).
- Поиск `ffmpeg.exe` рядом с приложением, затем в `PATH`; понятная ошибка, если его нет (PLAN C3).
- Загрузка моделей whisper (`transcribe::models`): tiny/small/medium/large-v3 с Hugging Face в `models/`, прогресс, отмена, проверка размера и SHA-256, запись через `.tmp`; `cleanup_tmp` чистит и `models/*.tmp` (PLAN D1).
- Зависимости `rust-app/src-tauri`: reqwest =0.12.28 (blocking, native-tls: SChannel на Windows), sha2 =0.10.9 (PLAN D1).
- Расшифровка `transcribe::whisper`: `Transcriber` (whisper-rs =0.16.0), сегменты с метками в миллисекундах и язык (заданный или определённый); cargo-фича `cuda` включена по умолчанию, `--no-default-features` собирает только CPU (PLAN D2).
- Режимы устройства «Авто», «Только GPU», «Только CPU» (`DeviceMode`): откат на CPU только в «Авто»; устройство указывается в прогрессе (PLAN D3).
- Отмена расшифровки через `AtomicBool` и abort-колбэк whisper (PLAN D4).
- Диаризация (`diarize`): модели pyannote-segmentation-3-0 и 3D-Speaker CAM++ (zh/en) с проверкой SHA-256 в `models/diarize/`; `Diarizer` на sherpa-onnx, число говорящих «Авто» или задано; сопоставление реплик с сегментами по наибольшему перекрытию; выключена по умолчанию, при выключенной расшифровка не меняется; порог кластеризации в настройках, по умолчанию 0,85 (PLAN E1, E2, E3, E6).
- Поле `speaker` у сегментов расшифровки (`transcript.json` в папке записи, `Storage::read_transcript`/`write_transcript`) и поле `speakers` в `meta.json` (`schema` 2, миграция 1 → 2) (PLAN E4).
- Зависимость sherpa-onnx =2.0.0 (фича `shared`: рядом с exe лежат `sherpa-onnx-c-api.dll`, `onnxruntime.dll`; статическая сборка конфликтует с whisper.cpp по CRT); `build.rs` копирует эти DLL в `target/<профиль>/deps`, чтобы тесты не подхватывали старый `onnxruntime.dll` из System32 (PLAN E2).
- Языковая модель (`llm`): запуск `llama-server` дочерним процессом на свободном порту `127.0.0.1` с ожиданием `/health` и остановкой при выходе; выбор сборки CUDA или CPU по режиму устройства (откат на CPU только в «Авто»); клиент `/v1/chat/completions` с тайм-аутом и повтором; ответ из найденных фраз, если модели нет или она не ответила (PLAN G1–G5).
- Установка `llama-server` из официальных сборок llama.cpp (ggml-org, версия b11882, CPU и CUDA 13.4 с библиотеками cudart) с проверкой SHA-256 и безопасной распаковкой (PLAN G6).
- Каталог языковых моделей для русского: Gemma 4 12B (рекомендуется, 6,7 ГБ) и Gemma 4 E4B (4,2 ГБ), обе QAT; модели из установленной Ollama находятся и используются без скачивания; `llm::setup` строит список вариантов, предлагает уже имеющееся и считает, что и сколько недостающего скачать (PLAN G7).
- Скачивание с докачкой после обрыва (`download_file_resumable`) для больших файлов (PLAN G6, G7).
- Зависимость zip =9.1.2 (распаковка сборок llama.cpp) (PLAN G6).
- `llama-server` запускается с `--reasoning off` (иначе Gemma 4 тратит минуты на «рассуждения»), для CUDA слои выгружаются автоматически, а не `-ngl 999`: на 8 ГБ видеопамяти 12B отвечает за 2–3 с вместо 160 с (PLAN G1).
- Поиск (`search`): окна по времени ~25 с с перекрытием в один сегмент (F1); BM25 со стеммером Snowball для русского и стоп-словами из прежней версии (F2); эмбеддинги fastembed, модель paraphrase-multilingual-MiniLM-L12-v2 (квантованная), индекс `embeddings.bin` в папке записи с проверкой модели (F3); гибридный результат 0,55 × слова + 0,45 × смысл, сужение до реплик по теме, отсев пересекающихся результатов (F4); вопросы по говорящему: «говорящий N», «спикер N» или имя в любом падеже (F5); эталон в `tests/fixtures/` и тест `tests/search_eval.rs` (F6) (PLAN F1–F6).
- Зависимости: rust-stemmers =1.2.0 (в PLAN назван rust-stemmer, такого крейта нет), fastembed =7.5.0 без фич по умолчанию (`ort-download-binaries-native-tls`, `hf-hub-native-tls`). Два ONNX Runtime (статический у fastembed и DLL у sherpa-onnx) работают в одном процессе, проверено тестом (PLAN F3).
- Проверены сборки на этой машине: whisper-rs =0.16.0 (CPU и CUDA 13.4), sherpa-onnx =2.0.0 и fastembed =7.5.0. В проект пока не добавлены (PLAN A2, A3).
- Модуль `queue`: очередь обработки с одним воркером в порядке поставки, при старте записи `processing` возвращаются в очередь, отмена текущей и ожидающей записи, остановка с пометкой «прервано»; `queue::pipeline` собирает ffmpeg, whisper и диаризацию (PLAN H1).
- Запрет второго экземпляра: `tauri-plugin-single-instance` =2.5.4, повторный запуск возвращает фокус окну (PLAN H2).
- Журнал `tracing` в `app.log` каталога данных (`logging`): tracing =0.1.44, tracing-subscriber =0.3.23; файл больше 5 МБ при старте переносится в `app.log.old` (PLAN H6).
- Настройки приложения (`settings.json`): модель whisper, язык, устройство, диаризация, число говорящих, порог, модель LLM; проверка значений, значения по умолчанию для недостающих полей (PLAN H3).
- Команды Tauri: `upload`, `list`, `get`, `delete`, `cancel`, `ask`, `clip`, `transcript_txt`, `get_settings`, `set_settings`; логика в `service` без привязки к Tauri. `delete` отказывает для записи в обработке (PLAN H3).
- События `state` (смена статуса записи) и `progress` (этап, процент, устройство) для интерфейса (PLAN H4).
- Закрытие окна: текущая запись помечается «прервано», очередь останавливается (ожидание до 10 с), `llama-server` завершается (PLAN H5).

### Изменено
- README и `CLAUDE.md` описывают Rust-приложение: проверки `cargo check` и `cargo test`, Python-команд больше нет (PLAN K).

### Удалено
- Python-версия: `app.py`, `static/`, `run.bat`, `run.sh`, `requirements.txt`, `requirements-gpu.txt`, `requirements-dev.txt`, `tests/`, `pytest.ini`, `.venv`. Код остался в истории git (коммит `d2d1f30`). Записи в `data/` и `models/` не тронуты, их перенос не нужен (PLAN K).

## [0.1.0] - 2026-10-25

Первая версия с номером. Состояние до версионирования, описано по PLAN.md.

### Добавлено
- Загрузка аудио и видео, расшифровка через faster-whisper (small, medium, large-v3).
- Очередь обработки, отдельный процесс расшифровки, остановка удалением записи.
- Расшифровка на NVIDIA CUDA с откатом на процессор.
- Этапы обработки в интерфейсе.
- Вопросы по записи: поиск BM25 и по смыслу (fastembed), ответ через Ollama или по найденным фразам.
- Прослушивание и скачивание найденных отрезков.
