"""Zero-download deterministic OpenAI-compatible HTTP stub for local Docker Compose Mem0 tests.

Implements `/v1/embeddings` (1536-dim normalized vectors with semantic synonym
buckets + n-gram hashing) and `/v1/chat/completions` (fact extraction and
contradiction superseding) using only Python 3 stdlib — zero model weights and
zero paid API keys.
"""

from __future__ import annotations

import hashlib
import json
import math
import os
import re
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

DIMS = 1536
PORT = int(os.environ.get("PORT", "8080"))

# Curated engineering concept buckets so semantic cosine search in pgvector
# connects related phrasing even with zero literal substring overlap.
CONCEPT_BUCKETS: list[tuple[str, set[str]]] = [
    ("concept:rollback", {"rollback", "revert", "reverted", "undo", "backout", "procedure", "release", "deploy", "deployment", "v1", "v2"}),
    ("concept:staging", {"staging", "stage", "deploy", "deployed", "deployment", "region", "cluster", "environment", "eu", "us", "west", "east", "moved"}),
    ("concept:database", {"database", "postgres", "postgresql", "pgvector", "migration", "schema", "query", "sql", "backup", "replica"}),
    ("concept:auth", {"auth", "oauth", "token", "secret", "vault", "credential", "login", "sso", "jwt", "session"}),
    ("concept:incident", {"incident", "outage", "alert", "pager", "oncall", "triage", "runbook", "postmortem", "error", "latency"}),
    ("concept:schedule", {"schedule", "cron", "cadence", "daily", "weekly", "hourly", "timer", "report", "standup"}),
]

STOPWORDS = {
    "the", "and", "for", "with", "that", "this", "from", "are", "was", "were",
    "have", "has", "had", "not", "but", "you", "your", "our", "we", "they",
    "where", "what", "when", "how", "why", "who", "did", "does", "can", "will",
    "into", "onto", "about", "user", "assistant", "moved", "now", "lives",
}


def _tokens(text: str) -> list[str]:
    return re.findall(r"[a-z0-9]+", text.lower())


def _add_hash(vec: list[float], feature: str, weight: float) -> None:
    digest = hashlib.sha256(feature.encode("utf-8")).digest()
    idx = int.from_bytes(digest[:4], "big") % DIMS
    sign = 1.0 if (digest[4] & 1) == 0 else -1.0
    vec[idx] += sign * weight


def _embed(text: str) -> list[float]:
    vec = [0.0] * DIMS
    toks = _tokens(text)
    tok_set = set(toks)
    for tok in toks:
        if len(tok) >= 2:
            _add_hash(vec, f"w:{tok}", 2.0)
        if len(tok) >= 4:
            for i in range(len(tok) - 2):
                _add_hash(vec, f"g:{tok[i:i + 3]}", 0.5)
    for name, members in CONCEPT_BUCKETS:
        hits = len(tok_set & members)
        if hits > 0:
            _add_hash(vec, name, 4.0 * math.sqrt(hits))
    norm = math.sqrt(sum(x * x for x in vec))
    if norm == 0.0:
        vec[0] = 1.0
        return vec
    return [x / norm for x in vec]


def _extract_facts(transcript: str) -> list[str]:
    facts: list[str] = []
    for raw_line in transcript.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        if ":" in line:
            role, body = line.split(":", 1)
            if role.strip().lower() in {"user", "assistant", "system"}:
                line = body.strip()
        for sentence in re.split(r"(?<=[.!?])\s+|\n+", line):
            s = sentence.strip()
            if len(s) >= 8 and not s.endswith("?"):
                facts.append(s)
    if not facts and transcript.strip():
        facts.append(transcript.strip())
    return facts[:8]


def _content_terms(text: str) -> set[str]:
    return {t for t in _tokens(text) if len(t) >= 3 and t not in STOPWORDS}


def _reconcile(payload: dict) -> dict:
    existing = payload.get("existing") or []
    new_fact = str(payload.get("new_fact") or "").strip()
    new_norm = " ".join(_tokens(new_fact))
    new_terms = _content_terms(new_fact)

    best_overlap = 0
    best_item = None
    for item in existing:
        old_text = str(item.get("text") or "").strip()
        if " ".join(_tokens(old_text)) == new_norm:
            return {"action": "NONE", "id": item.get("id"), "text": old_text}
        old_terms = _content_terms(old_text)
        overlap = len(new_terms & old_terms)
        if overlap > best_overlap:
            best_overlap = overlap
            best_item = item

    # If the new fact talks about the same subject (shared subject term) with
    # different details, supersede the older memory immediately.
    if best_item is not None and best_overlap >= 1:
        return {"action": "UPDATE", "id": best_item["id"], "text": new_fact}
    return {"action": "ADD", "text": new_fact}


class Handler(BaseHTTPRequestHandler):
    def log_message(self, _format: str, *_args: object) -> None:
        return

    def _send_json(self, status: int, body: dict) -> None:
        raw = json.dumps(body).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def do_GET(self) -> None:
        if self.path == "/health":
            self._send_json(200, {"status": "ok"})
            return
        self._send_json(404, {"error": "not found"})

    def do_POST(self) -> None:
        length = int(self.headers.get("Content-Length", "0"))
        raw = self.rfile.read(length) if length > 0 else b"{}"
        body = json.loads(raw.decode("utf-8"))

        if self.path == "/v1/embeddings":
            inp = body.get("input", "")
            items = [inp] if isinstance(inp, str) else list(inp)
            data = [
                {"object": "embedding", "index": i, "embedding": _embed(str(text))}
                for i, text in enumerate(items)
            ]
            self._send_json(200, {"object": "list", "data": data, "model": body.get("model", "stub")})
            return

        if self.path == "/v1/chat/completions":
            messages = body.get("messages", [])
            system = next((m.get("content", "") for m in messages if m.get("role") == "system"), "")
            user = next((m.get("content", "") for m in messages if m.get("role") == "user"), "")
            if "new_fact" in system or "Compare new_fact" in system:
                result = _reconcile(json.loads(user))
            else:
                result = {"facts": _extract_facts(user)}
            self._send_json(
                200,
                {
                    "id": "chatcmpl-local-stub",
                    "object": "chat.completion",
                    "choices": [
                        {
                            "index": 0,
                            "message": {"role": "assistant", "content": json.dumps(result)},
                            "finish_reason": "stop",
                        }
                    ],
                },
            )
            return

        self._send_json(404, {"error": "not found"})


if __name__ == "__main__":
    ThreadingHTTPServer(("0.0.0.0", PORT), Handler).serve_forever()
