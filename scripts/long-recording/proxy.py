"""Мост: OpenAI-запрос приложения (/v1/chat/completions) -> Ollama /api/chat с контекстом 16384, как у llama-server приложения."""
import json
import sys
import time
import urllib.request
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

LOG = Path(__file__).parent / "proxy.log"
MODEL = "gemma4:12b"
NUM_CTX = 16384


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        opts = {"num_ctx": NUM_CTX, "temperature": body.get("temperature", 0.2), "num_predict": body.get("max_tokens", 600)}
        req = urllib.request.Request(
            "http://127.0.0.1:11434/api/chat",
            json.dumps({"model": MODEL, "messages": body["messages"], "stream": False, "options": opts, "think": False}).encode(),
            {"Content-Type": "application/json"},
        )
        t0 = time.time()
        try:
            with urllib.request.urlopen(req, timeout=3600) as r:
                d = json.load(r)
            text = d["message"]["content"]
            line = {
                "wall_s": round(time.time() - t0, 1), "prompt_tokens": d.get("prompt_eval_count"),
                "prompt_s": round(d.get("prompt_eval_duration", 0) / 1e9, 1), "out_tokens": d.get("eval_count"),
                "out_s": round(d.get("eval_duration", 0) / 1e9, 1), "chars_in": sum(len(m["content"]) for m in body["messages"]),
            }
            LOG.open("a", encoding="utf-8").write(json.dumps(line, ensure_ascii=False) + "\n")
            out = json.dumps({"choices": [{"message": {"role": "assistant", "content": text}}]}).encode()
            self.send_response(200)
        except Exception as e:  # noqa: BLE001
            out = json.dumps({"error": str(e)}).encode()
            self.send_response(500)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)


if __name__ == "__main__":
    LOG.write_text("", encoding="utf-8")
    HTTPServer(("127.0.0.1", 8099), H).serve_forever()
