"""Self-hosted Mem0-compatible HTTP memory service backed by Postgres pgvector.

Stores extracted facts inside the isolated `mem0` schema using cosine similarity
over pgvector embeddings. Uses any OpenAI-compatible endpoint (`OPENAI_BASE_URL`
and `OPENAI_API_KEY`) for fact extraction, contradiction superseding, and
embeddings — real OpenAI (`gpt-4.1-nano` + `text-embedding-3-small`) in dev/prod
or the deterministic local stub in Docker Compose tests.
"""

from __future__ import annotations

import hmac
import json
import os
import re
import uuid
from contextlib import asynccontextmanager
from typing import Any

import httpx
import psycopg
from fastapi import FastAPI, Header, HTTPException, Query
from pydantic import BaseModel, Field

DATABASE_URL = os.environ["DATABASE_URL"]
OPENAI_BASE_URL = os.environ.get("OPENAI_BASE_URL", "https://api.openai.com/v1").rstrip("/")
OPENAI_API_KEY = os.environ.get("OPENAI_API_KEY", "")
MEM0_API_KEY = os.environ.get("MEM0_API_KEY", "")
LLM_MODEL = os.environ.get("LLM_MODEL", "gpt-4.1-nano")
EMBEDDING_MODEL = os.environ.get("EMBEDDING_MODEL", "text-embedding-3-small")
EMBEDDING_DIMS = int(os.environ.get("EMBEDDING_DIMS", "1536"))
PGVECTOR_SCHEMA = os.environ.get("PGVECTOR_SCHEMA", "mem0")

if not re.fullmatch(r"[a-z_][a-z0-9_]{0,62}", PGVECTOR_SCHEMA):
    raise ValueError(f"unsafe PGVECTOR_SCHEMA: {PGVECTOR_SCHEMA!r}")

_http_client: httpx.AsyncClient | None = None


def _connect() -> psycopg.Connection[Any]:
    return psycopg.connect(DATABASE_URL, autocommit=True)


def _ensure_table(cur: psycopg.Cursor[Any]) -> None:
    cur.execute(f"""
        CREATE TABLE IF NOT EXISTS {PGVECTOR_SCHEMA}.memories (
            id UUID PRIMARY KEY,
            user_id TEXT NOT NULL,
            agent_id TEXT NOT NULL,
            visibility TEXT NOT NULL DEFAULT 'fleet',
            memory TEXT NOT NULL,
            metadata JSONB NOT NULL DEFAULT '{{}}'::jsonb,
            embedding public.vector({EMBEDDING_DIMS}) NOT NULL,
            created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
            updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
        )
    """)
    cur.execute(f"""
        CREATE INDEX IF NOT EXISTS idx_mem0_memories_scope
        ON {PGVECTOR_SCHEMA}.memories (user_id, agent_id, updated_at DESC)
    """)
    cur.execute(f"""
        CREATE INDEX IF NOT EXISTS idx_mem0_memories_shared
        ON {PGVECTOR_SCHEMA}.memories (user_id, updated_at DESC)
        WHERE visibility = 'shared'
    """)

    cur.execute(f"""
        CREATE TABLE IF NOT EXISTS {PGVECTOR_SCHEMA}.purged_scopes (
            user_id TEXT NOT NULL,
            agent_id TEXT,
            UNIQUE NULLS NOT DISTINCT (user_id, agent_id)
        )
    """)


def _lock_workspace(cur: psycopg.Cursor[Any], user_id: str) -> None:
    # Use the same short transaction lock for writes and both kinds of purge.
    cur.execute("SELECT pg_advisory_xact_lock(hashtextextended(%s, 0))", (user_id,))


def _init_schema() -> None:
    try:
        with _connect() as conn:
            with conn.cursor() as cur:
                _ensure_table(cur)
    except psycopg.errors.InvalidSchemaName:
        # Schema is created by `agentsfleetd migrate`; retry lazily per request.
        return


@asynccontextmanager
async def _lifespan(_app: FastAPI):
    global _http_client
    _init_schema()
    _http_client = httpx.AsyncClient(timeout=httpx.Timeout(12.0, connect=3.0))
    try:
        yield
    finally:
        await _http_client.aclose()
        _http_client = None


app = FastAPI(title="agentsfleet-mem0", lifespan=_lifespan)


def _require_auth(x_api_key: str | None, authorization: str | None) -> None:
    if not MEM0_API_KEY:
        return
    presented = x_api_key
    if not presented and authorization and authorization.lower().startswith("bearer "):
        presented = authorization[7:].strip()
    if not presented or not hmac.compare_digest(presented, MEM0_API_KEY):
        raise HTTPException(status_code=401, detail="invalid api key")


def _vec_literal(vec: list[float]) -> str:
    return "[" + ",".join(f"{x:.6f}" for x in vec) + "]"


async def _embed(text: str) -> list[float]:
    assert _http_client is not None
    resp = await _http_client.post(
        f"{OPENAI_BASE_URL}/embeddings",
        headers={"Authorization": f"Bearer {OPENAI_API_KEY}"},
        json={"model": EMBEDDING_MODEL, "input": text},
    )
    resp.raise_for_status()
    data = resp.json()["data"][0]["embedding"]
    if len(data) != EMBEDDING_DIMS:
        raise HTTPException(status_code=502, detail="embedding dimension mismatch")
    return [float(x) for x in data]


async def _chat_json(system: str, user: str) -> dict[str, Any]:
    assert _http_client is not None
    resp = await _http_client.post(
        f"{OPENAI_BASE_URL}/chat/completions",
        headers={"Authorization": f"Bearer {OPENAI_API_KEY}"},
        json={
            "model": LLM_MODEL,
            "temperature": 0,
            "response_format": {"type": "json_object"},
            "messages": [
                {"role": "system", "content": system},
                {"role": "user", "content": user},
            ],
        },
    )
    resp.raise_for_status()
    content = resp.json()["choices"][0]["message"]["content"]
    return json.loads(content)


class Message(BaseModel):
    role: str
    content: str


class AddRequest(BaseModel):
    messages: list[Message] = Field(default_factory=list)
    user_id: str
    agent_id: str
    metadata: dict[str, Any] = Field(default_factory=dict)


class SearchRequest(BaseModel):
    query: str
    user_id: str
    agent_id: str | None = None
    include_shared: bool = False
    limit: int = Field(default=10, ge=1, le=50)


@app.get("/health")
async def health() -> dict[str, str]:
    with _connect() as conn:
        with conn.cursor() as cur:
            cur.execute("SELECT 1")
    return {"status": "ok"}


@app.post("/memories")
async def add_memories(
    req: AddRequest,
    x_api_key: str | None = Header(default=None),
    authorization: str | None = Header(default=None),
) -> dict[str, Any]:
    _require_auth(x_api_key, authorization)
    if not req.messages:
        return {"results": []}

    transcript = "\n".join(f"{m.role}: {m.content}" for m in req.messages if m.content.strip())
    extracted = await _chat_json(
        "Extract durable factual statements from the conversation. Return JSON: {\"facts\": [\"...\"]}.",
        transcript,
    )
    facts = [str(f).strip() for f in extracted.get("facts", []) if str(f).strip()]
    if not facts:
        return {"results": []}

    visibility = "shared" if req.metadata.get("visibility") == "shared" else "fleet"
    results: list[dict[str, Any]] = []

    with _connect() as conn, conn.cursor() as cur:
        _ensure_table(cur)
    for fact in facts:
        vec = await _embed(fact)
        vec_str = _vec_literal(vec)
        with _connect() as conn, conn.cursor() as cur:
            cur.execute(
                f"""
                SELECT id::text, memory
                FROM {PGVECTOR_SCHEMA}.memories
                WHERE user_id = %s AND agent_id = %s
                ORDER BY embedding <=> %s::public.vector ASC
                LIMIT 5
                """,
                (req.user_id, req.agent_id, vec_str),
            )
            existing = [{"id": row[0], "text": row[1]} for row in cur.fetchall()]
        decision = await _chat_json(
            "Compare new_fact against existing memories. Return JSON: "
            "{\"action\": \"ADD\"|\"UPDATE\"|\"DELETE\"|\"NONE\", \"id\": \"...\", \"text\": \"...\"}. "
            "Use UPDATE with the existing id whenever new_fact contradicts or supersedes an existing memory.",
            json.dumps({"existing": existing, "new_fact": fact}),
        )
        action = str(decision.get("action", "ADD")).upper()
        text = str(decision.get("text") or fact).strip()
        target_id = decision.get("id")

        if action == "NONE":
            continue
        updated_vec = vec_str
        if action == "UPDATE" and target_id and text != fact:
            updated_vec = _vec_literal(await _embed(text))

        with _connect() as conn, conn.transaction(), conn.cursor() as cur:
            _lock_workspace(cur, req.user_id)
            cur.execute(
                f"SELECT 1 FROM {PGVECTOR_SCHEMA}.purged_scopes "
                "WHERE user_id = %s AND (agent_id IS NULL OR agent_id = %s)",
                (req.user_id, req.agent_id),
            )
            if cur.fetchone():
                return {"results": []}
            if action == "UPDATE" and target_id:
                cur.execute(
                    f"""
                    UPDATE {PGVECTOR_SCHEMA}.memories
                    SET memory = %s, metadata = %s::jsonb, visibility = %s,
                        embedding = %s::public.vector, updated_at = now()
                    WHERE id = %s::uuid AND user_id = %s AND agent_id = %s
                    RETURNING id::text
                    """,
                    (text, json.dumps(req.metadata), visibility, updated_vec, target_id, req.user_id, req.agent_id),
                )
                row = cur.fetchone()
                if row:
                    results.append({"id": row[0], "memory": text, "event": "UPDATE"})
                    continue
            elif action == "DELETE" and target_id:
                cur.execute(
                    f"""
                    DELETE FROM {PGVECTOR_SCHEMA}.memories
                    WHERE id = %s::uuid AND user_id = %s AND agent_id = %s
                    """,
                    (target_id, req.user_id, req.agent_id),
                )
                results.append({"id": str(target_id), "memory": text, "event": "DELETE"})
                continue

            mem_id = str(uuid.uuid4())
            cur.execute(
                f"""
                INSERT INTO {PGVECTOR_SCHEMA}.memories
                    (id, user_id, agent_id, visibility, memory, metadata, embedding)
                VALUES (%s::uuid, %s, %s, %s, %s, %s::jsonb, %s::public.vector)
                """,
                (mem_id, req.user_id, req.agent_id, visibility, text, json.dumps(req.metadata), vec_str),
            )
            results.append({"id": mem_id, "memory": text, "event": "ADD"})

    return {"results": results}


@app.post("/memories/search")
async def search_memories(
    req: SearchRequest,
    x_api_key: str | None = Header(default=None),
    authorization: str | None = Header(default=None),
) -> dict[str, Any]:
    _require_auth(x_api_key, authorization)
    if not req.query.strip():
        return {"results": []}

    vec_str = _vec_literal(await _embed(req.query))
    with _connect() as conn:
        with conn.cursor() as cur:
            _ensure_table(cur)
            if req.agent_id:
                cur.execute(
                    f"""
                    SELECT id::text, memory, agent_id, visibility, metadata,
                           1.0 - (embedding <=> %s::public.vector) AS score,
                           updated_at
                    FROM {PGVECTOR_SCHEMA}.memories
                    WHERE user_id = %s
                      AND (agent_id = %s OR (%s AND visibility = 'shared'))
                    ORDER BY embedding <=> %s::public.vector ASC, updated_at DESC
                    LIMIT %s
                    """,
                    (vec_str, req.user_id, req.agent_id, req.include_shared, vec_str, req.limit),
                )
            else:
                cur.execute(
                    f"""
                    SELECT id::text, memory, agent_id, visibility, metadata,
                           1.0 - (embedding <=> %s::public.vector) AS score,
                           updated_at
                    FROM {PGVECTOR_SCHEMA}.memories
                    WHERE user_id = %s
                    ORDER BY embedding <=> %s::public.vector ASC, updated_at DESC
                    LIMIT %s
                    """,
                    (vec_str, req.user_id, vec_str, req.limit),
                )
            rows = cur.fetchall()

    return {
        "results": [
            {
                "id": r[0],
                "memory": r[1],
                "agent_id": r[2],
                "visibility": r[3],
                "metadata": r[4] or {},
                "score": float(r[5]),
                "updated_at": r[6].isoformat() if r[6] else None,
            }
            for r in rows
        ]
    }


@app.get("/memories")
async def list_memories(
    user_id: str = Query(...),
    agent_id: str | None = Query(default=None),
    x_api_key: str | None = Header(default=None),
    authorization: str | None = Header(default=None),
) -> dict[str, Any]:
    _require_auth(x_api_key, authorization)
    with _connect() as conn:
        with conn.cursor() as cur:
            _ensure_table(cur)
            if agent_id:
                cur.execute(
                    f"""
                    SELECT id::text, memory, agent_id, visibility, metadata, updated_at
                    FROM {PGVECTOR_SCHEMA}.memories
                    WHERE user_id = %s AND agent_id = %s
                    ORDER BY updated_at DESC
                    """,
                    (user_id, agent_id),
                )
            else:
                cur.execute(
                    f"""
                    SELECT id::text, memory, agent_id, visibility, metadata, updated_at
                    FROM {PGVECTOR_SCHEMA}.memories
                    WHERE user_id = %s
                    ORDER BY updated_at DESC
                    """,
                    (user_id,),
                )
            rows = cur.fetchall()

    return {
        "results": [
            {
                "id": r[0],
                "memory": r[1],
                "agent_id": r[2],
                "visibility": r[3],
                "metadata": r[4] or {},
                "updated_at": r[5].isoformat() if r[5] else None,
            }
            for r in rows
        ]
    }


@app.delete("/memories")
async def delete_memories(
    user_id: str = Query(...),
    agent_id: str | None = Query(default=None),
    x_api_key: str | None = Header(default=None),
    authorization: str | None = Header(default=None),
) -> dict[str, Any]:
    _require_auth(x_api_key, authorization)
    with _connect() as conn:
        with conn.cursor() as cur:
            _ensure_table(cur)
            with conn.transaction():
                _lock_workspace(cur, user_id)
                cur.execute(
                    f"INSERT INTO {PGVECTOR_SCHEMA}.purged_scopes (user_id, agent_id) "
                    "VALUES (%s, %s) ON CONFLICT DO NOTHING",
                    (user_id, agent_id),
                )
                if agent_id is not None:
                    cur.execute(
                        f"DELETE FROM {PGVECTOR_SCHEMA}.memories WHERE user_id = %s AND agent_id = %s",
                        (user_id, agent_id),
                    )
                else:
                    cur.execute(
                        f"DELETE FROM {PGVECTOR_SCHEMA}.memories WHERE user_id = %s",
                        (user_id,),
                    )
                deleted = cur.rowcount or 0
    return {"deleted": deleted}
