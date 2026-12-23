# afd_api_tenant

Workspace-facing HTTP handlers.

[Turn downloads](src/handler/turn/download.rs) scope each read to the workspace, fleet, turn and file. A generated download streams verified blocks and supports a single byte range. The same resource accepts a write-authorized cancellation or retry of an unfinished transfer.
