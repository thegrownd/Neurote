#!/usr/bin/env python3
"""
Lightweight, zero-dependency mock OpenAI upstream server for NEUROUTE k6 load & streaming
benchmarks (AC-038, NFR-PERF-001).

Python is strictly used here as benchmark/test tooling per AGENTS.md §2 (never main backend).
"""

import argparse
import json
import socket
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

JSON_RESPONSE = json.dumps(
    {
        "id": "chatcmpl-bench-mock",
        "object": "chat.completion",
        "created": 1734710000,
        "model": "gpt-4o-mini",
        "choices": [
            {
                "index": 0,
                "message": {"role": "assistant", "content": "ok"},
                "finish_reason": "stop",
            }
        ],
        "usage": {
            "prompt_tokens": 8,
            "completion_tokens": 2,
            "total_tokens": 10,
        },
    }
).encode("utf-8")

SSE_CHUNKS = [
    b'data: {"id":"chatcmpl-bench-sse","object":"chat.completion.chunk","created":1734710000,"model":"gpt-4o-mini","choices":[{"index":0,"delta":{"role":"assistant","content":"Hello "},"finish_reason":null}]}\n\n',
    b'data: {"id":"chatcmpl-bench-sse","object":"chat.completion.chunk","created":1734710000,"model":"gpt-4o-mini","choices":[{"index":0,"delta":{"content":"NEUROUTE!"},"finish_reason":"stop"}],"usage":{"prompt_tokens":8,"completion_tokens":2,"total_tokens":10}}\n\n',
    b"data: [DONE]\n\n",
]

MODELS_RESPONSE = json.dumps(
    {"object": "list", "data": [{"id": "gpt-4o-mini", "object": "model"}]}
).encode("utf-8")


class FastMockHandler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        # Suppress per-request console logging during benchmarks so I/O never throttles throughput.
        return

    def setup(self):
        super().setup()
        self.connection.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)

    def do_GET(self):
        if self.path.endswith("/models"):
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(MODELS_RESPONSE)))
            self.end_headers()
            self.wfile.write(MODELS_RESPONSE)
            return

        body = b'{"status":"ok"}'
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length > 0 else b"{}"
        try:
            payload = json.loads(raw)
        except Exception:
            payload = {}

        if payload.get("stream") is True:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-cache")
            self.send_header("Connection", "close")
            self.end_headers()
            for chunk in SSE_CHUNKS:
                self.wfile.write(chunk)
                self.wfile.flush()
            self.close_connection = True
            return

        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(JSON_RESPONSE)))
        self.end_headers()
        self.wfile.write(JSON_RESPONSE)


class FastThreadingServer(ThreadingHTTPServer):
    allow_reuse_address = True
    daemon_threads = True
    request_queue_size = 256


def main():
    parser = argparse.ArgumentParser(description="Fast mock OpenAI upstream for NEUROUTE benchmarks")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=18081)
    args = parser.parse_args()

    server = FastThreadingServer((args.host, args.port), FastMockHandler)
    print(f"[mock-upstream] listening on http://{args.host}:{args.port} at {time.strftime('%H:%M:%S')}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()
