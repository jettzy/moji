"""Сколько токенов занимает кусок расшифровки и как быстро Gemma 4 12B читает его (через Ollama)."""
import json
import sys
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).parent
MODEL = "gemma4:12b"


def chat(messages, **options):
    body = {"model": MODEL, "messages": messages, "stream": False, "options": options}
    req = urllib.request.Request("http://127.0.0.1:11434/api/chat", json.dumps(body).encode(), {"Content-Type": "application/json"})
    t0 = time.time()
    with urllib.request.urlopen(req, timeout=3600) as r:
        data = json.load(r)
    data["wall"] = time.time() - t0
    return data


def chunk(lines, limit):
    out, cur = [], ""
    for line in lines:
        if cur and len(cur) + len(line) + 1 > limit:
            out.append(cur)
            cur = ""
        cur = f"{cur}\n{line}" if cur else line
    if cur:
        out.append(cur)
    return out


if __name__ == "__main__":
    limit = int(sys.argv[1])
    ngpu = int(sys.argv[2]) if len(sys.argv) > 2 else None
    lines = (HERE / "t1.0.txt").read_text(encoding="utf-8").split("\n")
    text = chunk(lines, limit)[0]
    opts = {"num_ctx": 32768, "num_predict": 1, "temperature": 0.2}
    if ngpu is not None:
        opts["num_gpu"] = ngpu
    msgs = [{"role": "system", "content": "Ты помощник, который отвечает на вопросы по расшифровке записи."},
            {"role": "user", "content": f"Расшифровка записи:\n{text}\n\nВопрос: О чём запись?"}]
    d = chat(msgs, **opts)
    n = d.get("prompt_eval_count")
    pe = d.get("prompt_eval_duration", 0) / 1e9
    print(json.dumps({
        "chars": len(text), "tokens": n, "chars_per_token": round(len(text) / n, 2) if n else None,
        "prompt_eval_s": round(pe, 1), "tok_per_s": round(n / pe, 1) if pe else None,
        "load_s": round(d.get("load_duration", 0) / 1e9, 1), "wall_s": round(d["wall"], 1), "num_gpu": ngpu,
    }, ensure_ascii=False))
