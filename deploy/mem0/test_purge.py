"""Regression coverage against a migrated pgvector database (DATABASE_URL)."""

import asyncio
import unittest
import uuid
from unittest.mock import AsyncMock, patch

import httpx

import server


class PurgeDuringIngest(unittest.IsolatedAsyncioTestCase):
    async def exercise_purge(self, whole_workspace: bool) -> None:
        workspace, fleet, sibling = (str(uuid.uuid4()) for _ in range(3))
        reached_write = asyncio.Event()
        resume = asyncio.Event()

        async def decide(prompt, _payload):
            if prompt.startswith("Extract"):
                return {"facts": ["staging uses canaries"]}
            reached_write.set()
            await resume.wait()
            return {"action": "ADD"}

        def turn(agent):
            return {
                "user_id": workspace, "agent_id": agent, "metadata": {"visibility": "shared"},
                "messages": [{"role": "user", "content": "staging uses canaries"}],
            }

        transport = httpx.ASGITransport(app=server.app)
        headers = {"x-api-key": server.MEM0_API_KEY}
        with patch.object(server, "_chat_json", side_effect=decide), patch.object(
            server, "_embed", new=AsyncMock(return_value=[1.0] * server.EMBEDDING_DIMS)
        ):
            async with httpx.AsyncClient(transport=transport, base_url="http://mem0", headers=headers) as client:
                inflight = asyncio.create_task(client.post("/memories", json=turn(fleet)))
                try:
                    await asyncio.wait_for(reached_write.wait(), timeout=5)
                    scope = {"user_id": workspace}
                    if not whole_workspace:
                        scope["agent_id"] = fleet
                    purge = await client.delete("/memories", params=scope)
                    purge.raise_for_status()
                finally:
                    resume.set()
                response = await inflight
                response.raise_for_status()
                self.assertEqual(response.json()["results"], [])
                search = await client.post("/memories/search", json={
                    "user_id": workspace, "agent_id": sibling, "include_shared": True, "query": "staging",
                })
                search.raise_for_status()
                self.assertEqual(search.json()["results"], [])
                sibling_write = await client.post("/memories", json=turn(sibling))
                sibling_write.raise_for_status()
                self.assertEqual(len(sibling_write.json()["results"]), 0 if whole_workspace else 1)

    async def test_deleted_fleet_cannot_repopulate_shared_memory(self):
        await self.exercise_purge(whole_workspace=False)

    async def test_deleted_workspace_rejects_late_writes_from_all_fleets(self):
        await self.exercise_purge(whole_workspace=True)
