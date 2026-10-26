"""Синтетическая расшифровка для проверки режима «по частям» (PLAN L10).

Текст берётся из русских документов проекта (живой русский язык, разный словарь), режется на
реплики по 80-130 знаков (как сегменты whisper), раскладывается по времени (в среднем 6-8 с)
и по трём-четырём говорящим. В известные моменты вставлены «иголки»: решения и факты,
которые итоговый ответ должен найти. Формат строк тот же, что у transcript_lines в приложении:
«[м:сс] Говорящий N: текст».
"""
import json
import random
import re
import sys
from pathlib import Path

ROOT = Path(r"E:\Загрузки\transcribe-app\transcribe-app")
SOURCES = ["PLAN.md", "CHANGELOG.md", "README.md", "VERSIONING.md", "CLAUDE.md", "THIRD-PARTY-NOTICES.md"]

NEEDLES = [
    # (доля записи, текст реплики)
    (0.08, "Значит, договорились: релиз веб-версии переносим на пятницу, тестировщикам нужно больше времени."),
    (0.27, "Бюджет на закупку устройств для лаборатории утвердили: триста тысяч рублей, ответственный Игорь."),
    (0.46, "Решили, что мобильное приложение выпускаем на неделю позже, из-за двух критичных ошибок."),
    (0.63, "Окончательно решили: демонстрацию клиенту проводим девятнадцатого числа в Казани."),
    (0.82, "Ещё одно решение: поддержку первой линии передаём подрядчику с первого числа."),
]


def sentences():
    out = []
    for name in SOURCES:
        text = (ROOT / name).read_text(encoding="utf-8")
        text = re.sub(r"[`*#|>_\[\]]", " ", text)
        text = re.sub(r"\(http[^)]*\)|https?://\S+", " ", text)
        text = re.sub(r"[A-Za-z0-9_./\\:=+\-]{6,}", " ", text)
        for part in re.split(r"(?<=[.!?])\s+|\n+", text):
            part = re.sub(r"\s+", " ", part).strip()
            if len(part) >= 25 and sum(c.isalpha() and "а" <= c.lower() <= "я" or c in "ёЁ" for c in part) > 0.6 * len(part):
                out.append(part)
    return out


def build(hours, seed=1):
    rnd = random.Random(seed)
    pool = sentences()
    total_ms = int(hours * 3600 * 1000)
    needle_at = {int(total_ms * f): t for f, t in NEEDLES}
    lines, segments = [], []
    t = 0
    speaker = 0
    buf = ""
    pending = sorted(needle_at)
    while t < total_ms:
        if pending and t >= pending[0]:
            text = needle_at[pending.pop(0)]
        else:
            while len(buf) < 80:
                buf += " " + rnd.choice(pool)
            cut = rnd.randint(80, 130)
            cut = buf.rfind(" ", 0, cut) if len(buf) > cut else len(buf)
            text, buf = buf[:cut].strip(), buf[cut:].strip()
        dur = max(2000, int(len(text) / 15 * 1000))
        if rnd.random() < 0.25:
            speaker = rnd.randrange(4)
        sec = t // 1000
        h, m, s = sec // 3600, sec % 3600 // 60, sec % 60
        stamp = f"{h}:{m:02}:{s:02}" if h else f"{m}:{s:02}"
        lines.append(f"[{stamp}] Говорящий {speaker + 1}: {text}")
        segments.append({"start_ms": t, "end_ms": t + dur, "text": text, "speaker": speaker})
        t += dur + rnd.randint(200, 1500)
    return lines, segments


if __name__ == "__main__":
    hours = float(sys.argv[1])
    lines, segments = build(hours)
    out = Path(__file__).parent
    (out / f"t{hours}.txt").write_text("\n".join(lines), encoding="utf-8")
    (out / f"t{hours}.json").write_text(json.dumps({"language": "ru", "segments": segments}, ensure_ascii=False), encoding="utf-8")
    chars = sum(len(l) for l in lines) + len(lines)
    print(f"{hours} ч: {len(lines)} реплик, {chars} знаков, {chars / hours:.0f} знаков/час")
