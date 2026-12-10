FROM python:3.12-slim

WORKDIR /app

COPY requirements.txt .
RUN pip install --no-cache-dir -r requirements.txt

COPY server.py .

ENV HOST=0.0.0.0 \
    PORT=8888 \
    LLM_MODEL=gpt-4.1-nano \
    EMBEDDING_MODEL=text-embedding-3-small \
    EMBEDDING_DIMS=1536 \
    PGVECTOR_SCHEMA=mem0

EXPOSE 8888

CMD ["sh", "-c", "exec uvicorn server:app --host ${HOST:-0.0.0.0} --port ${PORT:-8888}"]
