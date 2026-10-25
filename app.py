"""
Локальное приложение: расшифровка записи (faster-whisper) + вопросы по записи.

На вопрос приложение находит короткие фрагменты, где об этом говорят,
и пишет короткий текстовый ответ. Всё работает на вашем компьютере.
"""
import json
import math
import os
import queue
import re
import shutil
import subprocess
import sys
import threading
import time
import traceback
import uuid
from collections import Counter
from pathlib import Path

import numpy as np
from flask import Flask, Response, abort, jsonify, request, send_file, send_from_directory

def add_cuda_dlls() -> None:
    """CUDA-библиотеки из pip (nvidia-cublas-cu12, nvidia-cudnn-cu12) лежат в site-packages/nvidia/*/bin;
    ctranslate2 ищет их по PATH, поэтому добавляем эти папки сами."""
    # Для новых видеокарт (RTX 50xx) код CUDA компилируется при первом запуске; со стандартным
    # маленьким кэшем он не сохраняется, и каждая загрузка модели шла бы 15–30 секунд.
    os.environ.setdefault("CUDA_CACHE_MAXSIZE", str(4 * 1024 ** 3))
    try:
        import nvidia
    except ImportError:
        return
    for root in nvidia.__path__:
        for b in Path(root).glob("*/bin"):
            os.environ["PATH"] = str(b) + os.pathsep + os.environ.get("PATH", "")
            if hasattr(os, "add_dll_directory"):
                os.add_dll_directory(str(b))


add_cuda_dlls()

BASE = Path(__file__).resolve().parent
DATA = Path(os.environ.get("DATA_DIR", BASE / "data"))
DATA.mkdir(parents=True, exist_ok=True)

app = Flask(__name__, static_folder=str(BASE / "static"), static_url_path="/static")
app.config["MAX_CONTENT_LENGTH"] = 4 * 1024 ** 3  # до 4 ГБ на файл

WHISPER_MODELS = ["small", "medium", "large-v3"]
MODEL_BYTES = {"small": 484e6, "medium": 1.53e9, "large-v3": 3.09e9}  # размер для прогресса скачивания
# auto — видеокарта, если CUDA-библиотеки работают, иначе процессор; можно задать cpu или cuda
WHISPER_DEVICE = os.environ.get("WHISPER_DEVICE", "auto")
DEVICE_RU = {"cuda": "видеокарте", "cpu": "процессоре"}
_whisper_cache = {}
_whisper_lock = threading.Lock()
_jobs = queue.Queue()  # расшифровываем по одной записи за раз, в порядке загрузки
_cancelled = set()  # записи, удалённые до конца обработки
_running = {"id": None, "proc": None}
_state_lock = threading.Lock()
_index_cache = {}


class Cancelled(Exception):
    pass


def check_cancel(rec_id: str) -> None:
    if rec_id in _cancelled:
        raise Cancelled()


def set_meta(rec_id: str, **kw) -> None:
    """Обновление статуса из фоновой обработки: удалённую запись не трогаем."""
    if rec_id in _cancelled:
        return
    try:
        update_meta(DATA / rec_id, **kw)
    except FileNotFoundError:
        pass

# ---------------------------------------------------------------- хранилище


def rec_dir(rec_id: str) -> Path:
    if not re.fullmatch(r"[0-9a-f]{12}", rec_id or ""):
        abort(404)
    d = DATA / rec_id
    if not d.is_dir():
        abort(404)
    return d


def read_meta(d: Path) -> dict:
    return json.loads((d / "meta.json").read_text(encoding="utf-8"))


def write_meta(d: Path, meta: dict) -> None:
    tmp = d / "meta.json.tmp"
    tmp.write_text(json.dumps(meta, ensure_ascii=False), encoding="utf-8")
    tmp.replace(d / "meta.json")


def update_meta(d: Path, **kw) -> None:
    meta = read_meta(d)
    meta.update(kw)
    write_meta(d, meta)


def mark_interrupted() -> None:
    for d in DATA.iterdir():
        if (d / "meta.json").exists():
            m = read_meta(d)
            if m.get("status") not in ("ready", "error"):
                m["status"] = "error"
                m["error"] = "Обработка была прервана (приложение перезапускали)."
                write_meta(d, m)


# ---------------------------------------------------------------- текст / поиск

STOP = set(
    """и в во не что он на я с со как а то все она так его но да ты к у же вы за бы по только ее мне было вот от меня
еще нет о из ему теперь когда даже ну вдруг ли если уже или ни быть был него до вас нибудь опять уж вам ведь там потом
себя ничего ей может они тут где есть надо ней для мы тебя их чем была сам чтоб без будто чего раз тоже себе под будет
ж тогда кто этот того потому этого какой совсем ним здесь этом один почти мой тем чтобы нее сейчас были куда зачем всех
никогда можно при наконец два об другой хоть после над больше тот через эти нас про всего них какая много разве три эту
моя впрочем хорошо свою этой перед иногда лучше чуть том нельзя такой им более всегда конечно всю между это
какие какое каком каких какому почему сколько говорили говорят говорится обсуждали обсуждается""".split()
)


def stem(t: str) -> str:
    if len(t) <= 3:
        return t
    return t[: max(3, min(5, len(t) - 1))]


def stems(text: str) -> list:
    toks = re.findall(r"[a-zа-я0-9]+", text.lower().replace("ё", "е"))
    return [stem(t) for t in toks if t not in STOP and len(t) > 1]


def bm25(q_stems, docs, k1=1.5, b=0.75):
    n = len(docs)
    avg = (sum(len(d) for d in docs) / n) if n else 1
    avg = avg or 1
    df = Counter()
    for d in docs:
        df.update(set(d))
    out = []
    for d in docs:
        tf = Counter(d)
        s = 0.0
        for q in set(q_stems):
            if q in tf:
                idf = math.log(1 + (n - df[q] + 0.5) / (df[q] + 0.5))
                s += idf * tf[q] * (k1 + 1) / (tf[q] + k1 * (1 - b + b * len(d) / avg))
        out.append(s)
    return np.array(out, dtype=np.float32)


def make_chunks(segs, target=25.0):
    """Склеиваем соседние реплики в окна ~25 секунд, с перекрытием в одну реплику."""
    chunks = []
    n = len(segs)
    i = 0
    while i < n:
        start = segs[i]["start"]
        j = i
        while j < n and segs[j]["end"] - start <= target:
            j += 1
        if j == i:
            j = i + 1
        part = segs[i:j]
        chunks.append(
            {
                "start": part[0]["start"],
                "end": part[-1]["end"],
                "text": " ".join(s["text"] for s in part),
                "seg_from": i,
                "seg_to": j,
            }
        )
        if j >= n:
            break
        i = max(i + 1, j - 1)
    return chunks


# эмбеддинги (необязательны: без них работает поиск по словам)
_emb = {"model": None, "tried": False}
_emb_lock = threading.Lock()


def get_embedder():
    with _emb_lock:
        if not _emb["tried"]:
            _emb["tried"] = True
            try:
                from fastembed import TextEmbedding

                # не во временную папку: Windows её чистит, и модель качалась бы заново
                _emb["model"] = TextEmbedding(
                    "sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2",
                    cache_dir=str(BASE / "models" / "fastembed"),
                )
            except Exception as e:  # noqa: BLE001
                print("[embeddings] недоступны, работает только поиск по словам:", e)
        return _emb["model"]


def embed(texts):
    m = get_embedder()
    if m is None:
        return None
    arr = np.array(list(m.embed(texts)), dtype=np.float32)
    norms = np.linalg.norm(arr, axis=1, keepdims=True)
    norms[norms == 0] = 1
    return arr / norms


def load_index(rec_id: str) -> dict:
    d = rec_dir(rec_id)
    mtime = (d / "transcript.json").stat().st_mtime
    cached = _index_cache.get(rec_id)
    if cached and cached["mtime"] == mtime:
        return cached
    segs = json.loads((d / "transcript.json").read_text(encoding="utf-8"))
    chunks = json.loads((d / "chunks.json").read_text(encoding="utf-8"))
    emb = None
    if (d / "emb.npy").exists():
        emb = np.load(d / "emb.npy")
    idx = {
        "mtime": mtime,
        "segs": segs,
        "chunks": chunks,
        "tokens": [stems(c["text"]) for c in chunks],
        "emb": emb,
    }
    _index_cache[rec_id] = idx
    return idx


def refine(chunk, segs, q_stems, min_len=8.0):
    """Сужаем окно до реплик, где говорят о теме вопроса."""
    part = segs[chunk["seg_from"] : chunk["seg_to"]]
    qs = set(q_stems)
    scores = [len(qs & set(stems(s["text"]))) for s in part]
    if not part or max(scores) == 0:
        return chunk["start"], chunk["end"], chunk["text"]
    best = max(range(len(part)), key=lambda i: scores[i])
    lo = hi = best
    while part[hi]["end"] - part[lo]["start"] < min_len and (lo > 0 or hi < len(part) - 1):
        left = scores[lo - 1] if lo > 0 else -1
        right = scores[hi + 1] if hi < len(part) - 1 else -1
        if right >= left:
            hi += 1
        else:
            lo -= 1
    text = " ".join(s["text"] for s in part[lo : hi + 1])
    return part[lo]["start"], part[hi]["end"], text


def search(rec_id: str, question: str, k: int = 3):
    idx = load_index(rec_id)
    chunks = idx["chunks"]
    q = stems(question)
    lex = bm25(q, idx["tokens"]) if q else np.zeros(len(chunks), dtype=np.float32)
    lexn = lex / lex.max() if lex.max() > 0 else lex

    sem = None
    if idx["emb"] is not None:
        qv = embed([question])
        if qv is not None:
            sem = np.clip(idx["emb"] @ qv[0], 0, 1)

    if sem is not None:
        score = 0.55 * lexn + 0.45 * sem
        relevant = (lexn > 0) | (sem > 0.38)
    else:
        score = lexn
        relevant = lexn > 0
    order = [i for i in np.argsort(-score) if relevant[i]]

    picked = []
    for i in order:
        c = chunks[i]
        clash = False
        for j in picked:
            o = chunks[j]
            overlap = min(c["end"], o["end"]) - max(c["start"], o["start"])
            if overlap > 0.4 * min(c["end"] - c["start"], o["end"] - o["start"]):
                clash = True
                break
        if not clash:
            picked.append(i)
        if len(picked) >= k:
            break

    results = []
    for i in picked:
        start, end, text = refine(chunks[i], idx["segs"], q)
        results.append(
            {
                "start": round(max(0.0, start - 0.3), 2),
                "end": round(end + 0.3, 2),
                "text": text,
                "score": round(float(score[i]), 3),
            }
        )
    return results, q


# ---------------------------------------------------------------- ответ

SENT_SPLIT = re.compile(r"(?<=[.!?…])\s+")


def ollama_info():
    """Если на компьютере запущена Ollama — используем её для связного ответа."""
    import urllib.request

    try:
        with urllib.request.urlopen("http://127.0.0.1:11434/api/tags", timeout=0.6) as r:
            tags = json.loads(r.read().decode())
        names = [m["name"] for m in tags.get("models", [])]
    except Exception:  # noqa: BLE001
        return None
    want = os.environ.get("OLLAMA_MODEL")
    if want:
        return want if any(n.split(":")[0] == want.split(":")[0] for n in names) else None
    names = [n for n in names if "embed" not in n]
    return names[0] if names else None


def ts(sec: float) -> str:
    sec = int(sec)
    h, m, s = sec // 3600, sec % 3600 // 60, sec % 60
    return f"{h}:{m:02d}:{s:02d}" if h else f"{m}:{s:02d}"


def llm_answer(model, question, clips):
    import urllib.request

    ctx = "\n".join(f"[{ts(c['start'])}] {c['text']}" for c in clips)
    prompt = (
        "Ниже фрагменты расшифровки записи. Ответь на вопрос коротко (1–3 предложения), "
        "только по этим фрагментам. Если ответа в них нет, так и скажи.\n\n"
        f"Фрагменты:\n{ctx}\n\nВопрос: {question}\nОтвет:"
    )
    body = json.dumps({"model": model, "prompt": prompt, "stream": False}).encode()
    req = urllib.request.Request(
        "http://127.0.0.1:11434/api/generate", body, {"Content-Type": "application/json"}
    )
    with urllib.request.urlopen(req, timeout=180) as r:
        return json.loads(r.read().decode()).get("response", "").strip()


def extractive_answer(q_stems, clips):
    """Без языковой модели: берём самые подходящие предложения из найденных фрагментов."""
    qs = set(q_stems)
    cands = []
    for rank, c in enumerate(clips[:2]):
        for pos, sent in enumerate(s for s in SENT_SPLIT.split(c["text"]) if s.strip()):
            hit = len(qs & set(stems(sent)))
            cands.append((hit, -rank, -pos, rank, pos, sent.strip()))
    if not cands:
        return ""
    cands.sort(reverse=True)
    top = [c for c in cands[:2] if c[0] > 0] or cands[:1]
    top.sort(key=lambda c: (c[3], c[4]))
    return " ".join(c[5] for c in top)


# ---------------------------------------------------------------- расшифровка


def model_cache_bytes(name: str) -> int:
    from huggingface_hub.constants import HF_HUB_CACHE

    total = 0
    for f in (Path(HF_HUB_CACHE) / f"models--Systran--faster-whisper-{name}" / "blobs").glob("*"):
        try:
            total += f.stat().st_size
        except OSError:
            pass
    return total


def fetch_model(name: str, report) -> str:
    """Путь к модели; при первом запуске скачиваем её и показываем прогресс скачивания."""
    from faster_whisper.utils import download_model

    try:
        return download_model(name, local_files_only=True)
    except Exception:  # noqa: BLE001
        pass
    print(f"[whisper] скачиваю модель {name}…")
    done = threading.Event()

    def watch():
        total = MODEL_BYTES.get(name, 1e9)
        while not done.wait(1):
            got = model_cache_bytes(name)
            report(progress=min(0.99, got / total),
                   detail=f"скачивание модели {name}: {got / 1e9:.2f} из ≈{total / 1e9:.1f} ГБ (только в первый раз)")

    threading.Thread(target=watch, daemon=True).start()
    try:
        return download_model(name)
    finally:
        done.set()


def get_whisper(name: str, report):
    """Модель и устройство. Видеокарту берём, только если она действительно считает:
    без CUDA-библиотек (cuBLAS/cuDNN) faster-whisper падает или зависает на первом фрагменте."""
    with _whisper_lock:
        if name in _whisper_cache:
            return _whisper_cache[name]
        from faster_whisper import WhisperModel

        path = fetch_model(name, report)
        report(progress=0, detail=f"загрузка модели {name} в память")
        result = None
        if WHISPER_DEVICE in ("auto", "cuda"):
            try:
                import ctranslate2

                if ctranslate2.get_cuda_device_count() > 0:
                    m = WhisperModel(path, device="cuda", compute_type="auto")
                    list(m.transcribe(np.zeros(16000, dtype=np.float32), language="en")[0])
                    result = (m, "cuda")
            except Exception as e:  # noqa: BLE001
                if WHISPER_DEVICE == "cuda":
                    raise RuntimeError(f"Видеокарта недоступна: {e}") from e
                print(f"[whisper] видеокарта недоступна, считаю на процессоре: {e}")
        if result is None:
            result = (WhisperModel(path, device="cpu", compute_type="int8"), "cpu")
        print(f"[whisper] модель {name} загружена, считаю на {DEVICE_RU[result[1]]}")
        _whisper_cache[name] = result
        return result


def kill_tree(p) -> None:
    """Python из .venv на Windows запускает настоящий процесс дочерним, поэтому гасим всё дерево."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(p.pid)], capture_output=True)
    else:
        p.kill()


def run(cmd, rec_id=None, binary=False):
    """Внешняя программа; при удалении записи её процесс убивается."""
    p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    with _state_lock:
        _running["proc"] = p
        if rec_id in _cancelled:
            kill_tree(p)
    try:
        out, err = p.communicate()
    finally:
        with _state_lock:
            _running["proc"] = None
    if rec_id:
        check_cancel(rec_id)
    if p.returncode != 0:
        raise RuntimeError(err.decode(errors="replace").strip()[-600:] or "ошибка внешней программы")
    return out if binary else out.decode(errors="replace")


def load_pcm(path: Path, rec_id=None) -> np.ndarray:
    """Декодируем звук через ffmpeg в 16 кГц моно float32 (как ждёт Whisper), без PyAV."""
    out = run(["ffmpeg", "-v", "error", "-i", str(path), "-f", "s16le", "-ac", "1", "-ar", "16000", "pipe:1"],
              rec_id, binary=True)
    return np.frombuffer(out, dtype=np.int16).astype(np.float32) / 32768.0


def process(rec_id: str, src: Path, model_name: str, language: str) -> None:
    d = DATA / rec_id
    try:
        check_cancel(rec_id)
        print(f"[{rec_id}] начинаю обработку")
        set_meta(rec_id, status="converting", progress=0, detail="перевод звука в mp3")
        audio = d / "audio.mp3"
        run(["ffmpeg", "-y", "-i", str(src), "-vn", "-ac", "1", "-ar", "22050", "-b:a", "64k", str(audio)], rec_id)
        duration = float(
            run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", str(audio)], rec_id).strip()
        )
        set_meta(rec_id, duration=duration, status="loading_model", progress=0, detail=f"загрузка модели {model_name}")

        # Whisper считается в отдельном процессе: при удалении записи его можно сразу убить,
        # а сбой видеокарты не роняет и не подвешивает сервер.
        p = subprocess.Popen(
            [sys.executable, str(Path(__file__).resolve()), "--transcribe", str(audio), model_name, language],
            stdout=subprocess.PIPE,
            env={**os.environ, "PYTHONIOENCODING": "utf-8"},
        )
        with _state_lock:
            _running["proc"] = p
            if rec_id in _cancelled:
                kill_tree(p)
        segs, err, where, last = [], None, "", 0.0
        try:
            for line in p.stdout:
                try:
                    msg = json.loads(line)
                except ValueError:
                    print(line.decode("utf-8", errors="replace").rstrip())
                    continue
                if "seg" in msg:
                    s = msg["seg"]
                    segs.append(s)
                    if time.time() - last > 1:
                        set_meta(rec_id, progress=min(0.99, s["end"] / max(duration, 1)),
                                 detail=f"распознано {ts(s['end'])} из {ts(duration)} (на {where})")
                        last = time.time()
                elif "error" in msg:
                    err = msg["error"]
                else:
                    if "device" in msg:
                        where = DEVICE_RU[msg["device"]]
                    set_meta(rec_id, **msg)
            p.wait()
        finally:
            with _state_lock:
                _running["proc"] = None
        check_cancel(rec_id)
        if p.returncode != 0:
            raise RuntimeError(err or f"Расшифровка аварийно завершилась (код {p.returncode}).")
        if not segs:
            raise RuntimeError("В записи не найдено речи.")

        check_cancel(rec_id)
        set_meta(rec_id, status="indexing", progress=1, detail="подготовка поиска по записи")
        (d / "transcript.json").write_text(json.dumps(segs, ensure_ascii=False), encoding="utf-8")
        chunks = make_chunks(segs)
        (d / "chunks.json").write_text(json.dumps(chunks, ensure_ascii=False), encoding="utf-8")
        vecs = embed([c["text"] for c in chunks])
        if vecs is not None:
            np.save(d / "emb.npy", vecs)
        set_meta(rec_id, status="ready", progress=1, segments=len(segs), detail=None)
        print(f"[{rec_id}] готово: {len(segs)} реплик")
    except Cancelled:
        print(f"[{rec_id}] обработка отменена (запись удалена)")
    except Exception as e:  # noqa: BLE001
        traceback.print_exc()
        set_meta(rec_id, status="error", error=str(e), detail=None)
    finally:
        try:
            src.unlink()
        except OSError:
            pass


def transcribe_cli(audio: str, model_name: str, language: str) -> None:
    """Дочерний процесс расшифровки: статус и реплики построчно в JSON на stdout."""

    def emit(**kw):
        print(json.dumps(kw), flush=True)

    try:
        model, device = get_whisper(model_name, emit)
        emit(status="transcribing", progress=0, device=device,
             detail=f"поиск речи и распознавание первого фрагмента на {DEVICE_RU[device]}")
        seg_iter, _info = model.transcribe(
            load_pcm(Path(audio)),
            language=None if language == "auto" else language,
            beam_size=5,
            vad_filter=True,
            condition_on_previous_text=False,
        )
        for s in seg_iter:
            text = s.text.strip()
            if text:
                emit(seg={"start": round(s.start, 2), "end": round(s.end, 2), "text": text})
    except Exception as e:  # noqa: BLE001
        traceback.print_exc()
        emit(error=str(e))
        sys.exit(1)


def worker() -> None:
    while True:
        rec_id, src, model_name, language = _jobs.get()
        with _state_lock:
            _running["id"] = rec_id
        try:
            process(rec_id, src, model_name, language)
        finally:
            with _state_lock:
                _running["id"] = None
            if rec_id in _cancelled:
                shutil.rmtree(DATA / rec_id, ignore_errors=True)
                _cancelled.discard(rec_id)


# ---------------------------------------------------------------- HTTP


@app.get("/")
def index():
    return send_from_directory(app.static_folder, "index.html")


@app.get("/api/info")
def info():
    return jsonify(
        {
            "models": WHISPER_MODELS,
            "ollama_model": ollama_info(),
            "semantic": importlib_available("fastembed"),
        }
    )


def importlib_available(name):
    import importlib.util

    return importlib.util.find_spec(name) is not None


@app.post("/api/upload")
def upload():
    f = request.files.get("file")
    if not f or not f.filename:
        return jsonify({"error": "Файл не выбран"}), 400
    model = request.form.get("model", "small")
    if model not in WHISPER_MODELS:
        model = "small"
    language = request.form.get("language", "ru")
    if language not in ("ru", "en", "auto"):
        language = "ru"
    rec_id = uuid.uuid4().hex[:12]
    d = DATA / rec_id
    d.mkdir(parents=True)
    suffix = Path(f.filename).suffix.lower()[:8] or ".bin"
    src = d / f"source{suffix}"
    f.save(src)
    write_meta(
        d,
        {
            "id": rec_id,
            "name": Path(f.filename).stem,
            "status": "queued",
            "progress": 0,
            "model": model,
            "created": time.time(),
        },
    )
    _jobs.put((rec_id, src, model, language))
    return jsonify({"id": rec_id})


@app.get("/api/recordings")
def list_recordings():
    items = []
    for d in DATA.iterdir():
        if d.name in _cancelled:
            continue
        try:
            items.append(read_meta(d))
        except (OSError, ValueError):
            pass
    items.sort(key=lambda m: m.get("created", 0), reverse=True)
    return jsonify(items)


@app.get("/api/recordings/<rec_id>")
def get_recording(rec_id):
    d = rec_dir(rec_id)
    meta = read_meta(d)
    if meta["status"] == "ready":
        meta["segments_list"] = json.loads((d / "transcript.json").read_text(encoding="utf-8"))
    return jsonify(meta)


@app.delete("/api/recordings/<rec_id>")
def delete_recording(rec_id):
    d = rec_dir(rec_id)
    try:
        busy = read_meta(d).get("status") not in ("ready", "error")
    except (OSError, ValueError):
        busy = False
    with _state_lock:
        running = _running["id"] == rec_id
        if busy:
            # обработчик увидит отметку и бросит работу; очередь пойдёт дальше
            _cancelled.add(rec_id)
        if running and _running["proc"]:
            kill_tree(_running["proc"])
    if not running:
        # папку идущей обработки удалит сам обработчик, когда остановится
        shutil.rmtree(d, ignore_errors=True)
    _index_cache.pop(rec_id, None)
    return jsonify({"ok": True})


@app.get("/api/recordings/<rec_id>/audio")
def audio(rec_id):
    d = rec_dir(rec_id)
    return send_file(d / "audio.mp3", mimetype="audio/mpeg", conditional=True)


@app.get("/api/recordings/<rec_id>/clip")
def clip(rec_id):
    d = rec_dir(rec_id)
    try:
        start = max(0.0, float(request.args["start"]))
        end = float(request.args["end"])
    except (KeyError, ValueError):
        abort(400)
    if end <= start or end - start > 600:
        abort(400)
    p = subprocess.run(
        ["ffmpeg", "-v", "error", "-ss", str(start), "-t", str(end - start), "-i", str(d / "audio.mp3"),
         "-c:a", "libmp3lame", "-b:a", "64k", "-f", "mp3", "pipe:1"],
        capture_output=True,
    )
    if p.returncode != 0:
        abort(500)
    name = read_meta(d)["name"]
    fn = f"{name}_{ts(start).replace(':', '-')}.mp3"
    return Response(
        p.stdout,
        mimetype="audio/mpeg",
        headers={"Content-Disposition": "attachment; filename*=UTF-8''" + __import__("urllib.parse").parse.quote(fn)},
    )


@app.get("/api/recordings/<rec_id>/transcript.txt")
def transcript_txt(rec_id):
    d = rec_dir(rec_id)
    segs = json.loads((d / "transcript.json").read_text(encoding="utf-8"))
    body = "\n".join(f"[{ts(s['start'])}] {s['text']}" for s in segs)
    name = read_meta(d)["name"]
    return Response(
        body,
        mimetype="text/plain; charset=utf-8",
        headers={"Content-Disposition": "attachment; filename*=UTF-8''" + __import__("urllib.parse").parse.quote(name + ".txt")},
    )


@app.post("/api/recordings/<rec_id>/ask")
def ask(rec_id):
    d = rec_dir(rec_id)
    if read_meta(d)["status"] != "ready":
        return jsonify({"error": "Запись ещё обрабатывается"}), 409
    question = (request.get_json(silent=True) or {}).get("question", "").strip()
    if not question:
        return jsonify({"error": "Пустой вопрос"}), 400

    clips, q = search(rec_id, question)
    if not clips:
        return jsonify(
            {"answer": "В записи не нашлось фрагментов на эту тему. Попробуйте переформулировать вопрос.",
             "clips": [], "mode": "none"}
        )

    mode = "extractive"
    answer = ""
    model = ollama_info()
    if model:
        try:
            answer = llm_answer(model, question, clips)
            mode = f"ollama:{model}"
        except Exception as e:  # noqa: BLE001
            print("[ollama] ошибка, переключаюсь на простой ответ:", e)
    if not answer:
        answer = extractive_answer(q, clips)
        mode = "extractive"
    return jsonify({"answer": answer, "clips": clips, "mode": mode})


if __name__ == "__main__":
    if sys.argv[1:2] == ["--transcribe"]:
        transcribe_cli(*sys.argv[2:5])
        sys.exit(0)
    mark_interrupted()
    threading.Thread(target=worker, daemon=True).start()
    threading.Thread(target=get_embedder, daemon=True).start()  # заранее, чтобы не ждать на индексации
    port = int(os.environ.get("PORT", "5000"))
    print(f"\n  Откройте в браузере: http://127.0.0.1:{port}\n")
    app.run(host="127.0.0.1", port=port, threaded=True)
