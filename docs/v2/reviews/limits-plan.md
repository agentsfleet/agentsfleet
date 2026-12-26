---
type: reference
audience: contributor
verified: 2026-12-26
executable: false
---

# Limits plan: what was removed, and what stays

Indy approved 117 changes on Dec 25, 2026, after an audit of every limit in the repository.
This page lists each one with its commit, then the search for what was left, then every limit that remains.
The rule behind it is "No invented limits" in [the repository instructions](../../../.orly/LOCAL.md).

✅ means the change is on the branch of [pull request 962](https://github.com/agentsfleet/agentsfleet/pull/962).
A row that says "No limit is left" has no number any more.
The other rows link to [the configuration reference](../../architecture/config_reference.md), which holds today's number and what forces it.

One change is partial. Row A18 raised a file download from 300 s to 800 s, the most the web host allows.
Removing it needs a download link straight to storage, which is a change of its own.

## Changed


### Tasks and publishing to a pull request

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | T01 | Files one publication may change: 32 | no file count | No limit is left | `8d255a11db`, `41cbf3299d` |
| ✅ | T02 | Content one publication may carry: 1 MiB | 32 MiB, forced by the runner link | 🔒 [DT10](../../architecture/config_reference.md#durable-tasks-and-the-goal-check), ⚙️ [RN16](../../architecture/config_reference.md#sandboxes-and-runners) | `8d255a11db`, `41cbf3299d` |
| ✅ | T03 | Files in the repository: 200,000 | any repository can publish | No limit is left | `8d255a11db`, `41cbf3299d` |
| ✅ | T04 | Folder depth 32 and path 1,024 bytes | no depth; 4,096 bytes is Linux's own | 🔒 [FS08](../../architecture/config_reference.md#files-uploads-and-saves) | `8d255a11db`, `41cbf3299d` |
| ✅ | T05 | Workflow files refused (Indy, Nov 30: "Yes, remove it") | a fleet may change .github/workflows; the GitHub App still needs its workflow permission | No limit is left | `8d255a11db`, `41cbf3299d` |
| ✅ | T06 | Working out the change: 60 s and a 2 MiB answer | the run's own time, 32 MiB | ⚙️ [DT05](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `8d255a11db`, `41cbf3299d` |
| ✅ | T07 | Validation command: 600 s, 32 arguments | long test suites can validate | 🔒 [DT10](../../architecture/config_reference.md#durable-tasks-and-the-goal-check), ⚙️ [DT05](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `8d255a11db`, `41cbf3299d` |
| ✅ | T08 | Failed validation shows only the first 16 KiB, unmarked | you see the end of the log, where failures print | 🔒 [TL06](../../architecture/config_reference.md#tools-web-and-mcp-servers) | `8d255a11db`, `41cbf3299d` |
| ✅ | T09 | Refusal never says which rule | the fleet reads the real reason | No limit is left | `8d255a11db`, `41cbf3299d` |
| ✅ | T10 | Check runs on a pull request: 100, then the task blocks | reads every page | No limit is left | `03240997e4` |
| ✅ | T11 | One GitHub reply: 2 MiB, then the task blocks | 32 MiB, the runner link | ⚙️ [DT06](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `03240997e4` |
| ✅ | T12 | Lost publication searched in the newest 50 commits | finds it however many commits followed | No limit is left | `03240997e4` |
| ✅ | T13 | Reading a pull request: 5 tries, then the task blocks | GitHub trouble never blocks a task | 🔒 [DT07](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `d2e7d5cb47` |
| ✅ | T14 | The same recheck after a database error: 15 tries | keeps rechecking every 60 s | 🔒 [DT07](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `d2e7d5cb47` |
| ✅ | T15 | Task text sizes, still deployed | no limit, the code's default | ⚙️ [DT11](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `4d747dd697` |
| ✅ | T16 | Completion question identifier: 64 bytes | the text ceiling, 1,048,576 | No limit is left | `340a8ef465` |
| ✅ | T17 | Saved task conversation: 64 MiB | a long task can save | ⚙️ [FS06](../../architecture/config_reference.md#files-uploads-and-saves) | `c08774b53a` |
| ✅ | T18 | Saved file list: 64 MiB, checked only on restore | what saved can always be restored | No limit is left | `c08774b53a` |
| ✅ | T19 | History pieces of a saved task: 256 | goes with T17 | No limit is left | `c08774b53a` |
| ✅ | T20 | Files in a saved workspace: 400,000 | no count; the 16 GiB and 1 GiB sizes stay | No limit is left | `c08774b53a` |
| ✅ | T21 | Link path pieces: 8,192 | removed | No limit is left | `c08774b53a` |

### Goal check

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | G01 | Time for one goal check: 12 s | 5 minutes, the silence a chat model is already allowed | ⚙️ [DT01](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `7bc1e689ef`, `a81913cdde` |
| ✅ | G02 | Tries: 2 | 5 tries. | 🔒 [DT02](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `7bc1e689ef`, `b4f9873ca7` |
| ✅ | G03 | Whole goal check: 30 s | follows G01 | 🔒 [DT03](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `7bc1e689ef` |
| ✅ | G04 | Time kept for it at a slice's end: 1 minute (open P1 finding) | the check no longer eats the work time; closes finding 1 | ⚙️ [DT05](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `7bc1e689ef`, `17b1795ac7` |
| ✅ | G05 | Only `jev-1.14.0` is accepted although `jev-latest` is asked for | a new version from TypeSafe no longer stops every task | No limit is left | `8378c693f7`, `356d13fa4f` |
| ✅ | G07 | Message "the task's goal check gave no usable answer" | two plain reasons instead of one vague one | No limit is left | `7bc1e689ef`, `17b1795ac7` |
| ✅ | G06 | Evidence size assumes 2 bytes a token | matches C03 | 🌐 [EX04](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) | `8378c693f7` |

### Chat and context

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | C01 | Model request sends: 3 (already committed locally) | 5, which rides out short provider errors | ⚙️ [CH02](../../architecture/config_reference.md#chat-and-models), ⚙️ [CH03](../../architecture/config_reference.md#chat-and-models) | `64dced3cbe` |
| ✅ | C03 | Bytes per token: 2 (edited, uncommitted) | chats are summarized at their real size | No limit is left | `fc56886bb6`, `b4f9873ca7` |
| ✅ | C04 | History kept word for word: 2 exchanges | 20,000 tokens, always at least the last exchange | 🔒 [CX03](../../architecture/config_reference.md#context-and-summaries) | `5f9b045518` |
| ✅ | C05 | Read-only tool calls at once: 8 | every call of the step starts at once | No limit is left | `09d087a4cd` |
| ✅ | C06 | Question marked "expired" after 1 hour | no false "expired" | No limit is left | `6b41aedbf4`, `68c4a023d1`, `ac1e9c0ac6` |
| ✅ | C07 | Access card marked "timed out" after 30 days | no false "timed out" | No limit is left | `6b41aedbf4`, `68c4a023d1`, `ac1e9c0ac6` |
| ✅ | C08 | Five [context] keys nothing reads | dead settings gone | No limit is left | `1c6a0bd698` |
| ✅ | C09 | Folded messages in a saved turn: 16,384 | removed | No limit is left | `dd342a5cea` |
| ✅ | C10 | Model and provider name in a saved turn: 1,024 and 128 | both copies gone | No limit is left | `dd342a5cea` |
| ✅ | C11 | Trace of one run: 256 spans | long runs keep their whole trace | No limit is left | `76a54ced50` |
| ✅ | C12 | "up to 8 MiB each" in the fleet's instructions | fleets stop shrinking files; the code takes far more | No limit is left | `fcb3305dd2` |

### Tools, web and Model Context Protocol (MCP) servers

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | W01 | Web fetch and HTTP body: 1 MiB (already committed locally) | 5 MiB, Indy's number | 🔒 [TL14](../../architecture/config_reference.md#tools-web-and-mcp-servers) | `3658f2e0c8` |
| ✅ | W02 | Output of a process check: 16 KiB, and a notice: 4 KiB | one budget everywhere | 🔒 [TL06](../../architecture/config_reference.md#tools-web-and-mcp-servers) | `82dc033e54` |
| ✅ | W03 | MCP server start: 15 s | 30 s | 🔒 [TL20](../../architecture/config_reference.md#tools-web-and-mcp-servers) | `82dc033e54` |
| ✅ | W04 | MCP server check when registering: 15 s | 30 s | 🔒 [TL20](../../architecture/config_reference.md#tools-web-and-mcp-servers) | `82dc033e54` |
| ✅ | W05 | MCP tool pages when registering: 256 | no page count | No limit is left | `82dc033e54` |
| ✅ | W06 | MCP server name 128, address 2,048, header 128 | the text ceiling; each refusal names its field | 🔒 [TL23](../../architecture/config_reference.md#tools-web-and-mcp-servers), 🔒 [DB10](../../architecture/config_reference.md#database-and-bus) | `82dc033e54` |
| ✅ | W07 | MCP check error kept: 512 characters | whole error | No limit is left | `82dc033e54` |
| ✅ | W08 | Delivered file path: 1,024 bytes, then silently not delivered | 2,668 bytes, Postgres's index limit; a skipped file is reported. | 🔒 [FS08](../../architecture/config_reference.md#files-uploads-and-saves) | `82dc033e54` |

### Memory

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | M01 | Lookups per run: 3 | as many as it needs | No limit is left | `6dec9d213d` |
| ✅ | M02 | Time for a lookup: 3 s | 12 s; must end inside the runner's 20 s call | ⚙️ [ME01](../../architecture/config_reference.md#memory) | `6dec9d213d` |
| ✅ | M03 | Time to extract a turn's memory: 15 s | 2 minutes; nobody waits on it | ⚙️ [ME02](../../architecture/config_reference.md#memory) | `6dec9d213d` |
| ✅ | M04 | Turn text used to find related facts: 2,000 bytes | the embedding model's own limit (number to be confirmed on its page) | 🌐 [ME05](../../architecture/config_reference.md#memory) | `6dec9d213d` |
| ✅ | M05 | Facts shown to the memory model: 30, 15, 15 | no duplicate facts on large fleets | 🔒 [ME06](../../architecture/config_reference.md#memory) | `6dec9d213d` |
| ✅ | M06 | Candidates one search ranks: 100 | asking for 200 gives 200 | 🔒 [ME06](../../architecture/config_reference.md#memory) | `6dec9d213d` |
| ✅ | M07 | Memory settings lengths: 512, 128, 128 | removed | No limit is left | `6dec9d213d` |

### Subagents

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | S01 | Text handed to a subagent | the text ceiling; one count in the tool and the wire. Work kept on wip/raise-caps | 🔒 [CH01](../../architecture/config_reference.md#chat-and-models), 🔒 [DB10](../../architecture/config_reference.md#database-and-bus) | `4ffbe6e58c` |
| ✅ | S02 | Subagents stopped per call: 64 | removed | No limit is left | `4ffbe6e58c` |
| ✅ | S03 | Subagents in one list: 256, the rest hidden | paged for people and for the model. API CHANGE | ⚙️ [SA01](../../architecture/config_reference.md#subagents), ⚙️ [DM05](../../architecture/config_reference.md#daemon-requests-and-live-streams) | `4ffbe6e58c` |

### Schedules

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | H01 | Timer prompt: 4,096 characters | the text ceiling | No limit is left | `4ffbe6e58c` |
| ✅ | H02 | Longest timer delay: 365 days | removed | No limit is left | `4ffbe6e58c` |
| ✅ | H03 | Schedule message: 8,192 bytes | the text ceiling; the schedule list is paged first | No limit is left | `4ffbe6e58c` |
| ✅ | H04 | Time zone name: 64 bytes | removed | No limit is left | `4ffbe6e58c` |
| ✅ | H05 | Hourly webhook refresh loop (Indy, Nov 21: "Delete all now") | wakes when a webhook is due, not every hour | No limit is left | `f3d124897c` |

### Runner capacity

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | R01 | Runs per host: 64 (Indy, Nov 21: "Remove the 64") | worker_count is the only number. RUNS_MAX has about 15 users, all listed in sweep-rust.md section 6 | ⚙️ [RN09](../../architecture/config_reference.md#sandboxes-and-runners) | `9461e14642` |
| ✅ | R02 | Runner connections per daemon: 512 | no silent wait for the next runner | No limit is left | `9461e14642` |
| ✅ | R03 | Database pool 128; you said 100 | Indy's number, Dec 7 | ⚙️ [DB01](../../architecture/config_reference.md#database-and-bus) | `4d747dd697` |
| ✅ | R04 | Dev wake-up queue: 128, production 1,024 | dev behaves like production | ⚙️ [DB09](../../architecture/config_reference.md#database-and-bus) | `4d747dd697` |

### Apps, identity and text fields

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | X01 | Zoho events per webhook: 64, the rest lost | every ticket event is processed | No limit is left | `3568134983` |
| ✅ | X02 | "Already posted?" check: 50 pages; Linear and Zoho newest 25 only | no answer posted twice | ⚙️ [CN05](../../architecture/config_reference.md#apps-and-webhooks) | `3568134983` |
| ✅ | X03 | API keys listed: 2,000 | every key, and a right total | No limit is left | `3568134983` |
| ✅ | X04 | Replies read from identity and app vendors: 16 to 256 KiB | 1 MiB, the one body bound | 🔒 [AU05](../../architecture/config_reference.md#sign-in-and-secrets) | `3568134983` |
| ✅ | X05 | A secret's value: 4 KiB | certificates and cluster files fit; how secrets are stored is untouched | ⚙️ [DM03](../../architecture/config_reference.md#daemon-requests-and-live-streams) | `7e80fa7af0` |
| ✅ | X06 | Approval note: 4,096 bytes | removed | No limit is left | `7e80fa7af0` |
| ✅ | X07 | Trigger fields: 64, 255, 64, 255, 32, 128 | removed | 🔒 [DB10](../../architecture/config_reference.md#database-and-bus), 🔒 [CN09](../../architecture/config_reference.md#apps-and-webhooks) | `7e80fa7af0` |
| ✅ | X08 | A cron trigger nothing can create | dead code | No limit is left | `7e80fa7af0` |
| ✅ | X09 | Repository 256 and branch 256 bytes | 2,668 (Postgres index) and 4,096 (Linux path) | No limit is left | `7e80fa7af0` |
| ✅ | X10 | Provider name on a platform key: 32 | a provider you can add can also get a key | 🔒 [DM12](../../architecture/config_reference.md#daemon-requests-and-live-streams) | `7e80fa7af0` |
| ✅ | X11 | Workspace name 128, model label 128, API key name 64 | 2,668 bytes, Postgres's index limit | 🔒 [DB10](../../architecture/config_reference.md#database-and-bus) | `7e80fa7af0` |
| ✅ | X12 | List filters: 200, 256, 128 | removed | 🔒 [DM11](../../architecture/config_reference.md#daemon-requests-and-live-streams) | `7e80fa7af0` |
| ✅ | X13 | Storage endpoint: 160 bytes | removed | No limit is left | `7e80fa7af0`, `da198c65d1` |
| ✅ | X14 | Slack thread read: 1.5 s, and pages already read thrown away | the fleet sees most of the thread instead of none | ⚙️ [CN06](../../architecture/config_reference.md#apps-and-webhooks) | `39c6f11335` |
| ✅ | X15 | Upload size repeated in the database | one number, in the code. | No limit is left | `7e80fa7af0` |

### App

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | A01 | Send gives up after 30 s | large files on slow links finish | No limit is left | `e7a3726c55` |
| ✅ | A02 | Create a fleet gives up after 60 s | as A01 | No limit is left | `e7a3726c55` |
| ✅ | A03 | App timeouts: proxy 30, 10, 30, 60 s and task reads 10, 30 s (you deleted these Nov 22) | only the hosting platform's limit remains | No limit is left | `e7a3726c55` |
| ✅ | A04 | File refused if sign-in takes over 5 s | removed | No limit is left | `e7a3726c55` |
| ✅ | A05 | Reading a finished turn: 10 s | very long replies settle | No limit is left | `e7a3726c55` |
| ✅ | A06 | Missed messages: 5 tries | retries for ever, as the live stream does | 🔒 [AP04](../../architecture/config_reference.md#app) | `b046e029be` |
| ✅ | A07 | A page that failed: 3 tries | no button to press | 🔒 [AP04](../../architecture/config_reference.md#app) | `b046e029be` |
| ✅ | A08 | Task read: 4 tries | removed | 🔒 [AP04](../../architecture/config_reference.md#app) | `b046e029be` |
| ✅ | A09 | Sign out other sessions: 100 pages, offset 10,000 | removed | 🔒 [AP08](../../architecture/config_reference.md#app) | `a8bd419aa0` |
| ✅ | A10 | Unsent message deleted after 24 hours | removed | No limit is left | `5b9b8c4657` |
| ✅ | A11 | Server Action body: 1 MB (framework default) | needed by X05 and X06 | 🔒 [AP01](../../architecture/config_reference.md#app) | `1d2d4471d1` |
| ✅ | A12 | Billing months: 12 | removed | No limit is left | `a8bd419aa0` |
| ✅ | A13 | Preview link: 2,048 characters | removed | No limit is left | `d3845dc91f`, `8cf47cf1cc` |
| ✅ | A14 | Activity line cut at 256, unmarked | removed | No limit is left | `d3845dc91f`, `8cf47cf1cc` |
| ✅ | A15 | Workspace notice: 2.8 s | errors can be read | 🔒 [AP06](../../architecture/config_reference.md#app) | `1d2d4471d1` |
| ✅ | A16 | Things hidden without saying so | hidden things are named | No limit is left | `1b44ac6204` |
| ✅ | A17 | Copies of server limits: 20 MiB, 64, 128, 32, 2,048, 100 | one source: the server | No limit is left | `a081b9a9f4`, `e7a3726c55`, `ee5607eef2`, `9a0c27909b`, `4605de2798` |
| ✅ | A18 | File download ends at 300 s | 800 s, the most the web host allows | 🌐 [EX08](../../architecture/config_reference.md#app) | `1d2d4471d1` |

### Command line

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | L01 | One request: 30 s | you deleted this Nov 22; it came back Dec 7 | No limit is left | `4a8b337d1b` |
| ✅ | L02 | Live output given up after 2 s | as every other connect | 🔒 [CL01](../../architecture/config_reference.md#command-line) | `4a8b337d1b` |
| ✅ | L03 | Work details: 5 s, and only the last 128 activity items | removed | No limit is left | `4a8b337d1b` |
| ✅ | L04 | fleet logs cuts replies at 80 with no mark; "More:" fails; subagent errors hidden | removed | No limit is left | `8d0b1c9917` |
| ✅ | L05 | memory search hides matches past 50 | says more exist | No limit is left | `8d0b1c9917` |
| ✅ | L06 | Tool lines remembered: 600 | removed | No limit is left | `2dd69109da` |
| ✅ | L07 | Copies of server limits: 20 MiB, 252 bytes, defaults 20 and 100 (both wrong) | one source: the server | No limit is left | `2dd69109da` |

### Deploy and models

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | D01 | Resume from a checkpoint: off in production | production resumes, as dev does | ⚙️ [FS11](../../architecture/config_reference.md#files-uploads-and-saves) | `31cc12d885` |
| ✅ | D02 | API deploy: 5 s to finish requests (Fly's default) | the daemon needs up to 25 s | 🔒 [DP01](../../architecture/config_reference.md#deployment) | `711314b540` |
| ✅ | D03 | Self-hosted stop time: 10 s (Docker's default) | as D02 | 🔒 [DP01](../../architecture/config_reference.md#deployment) | `711314b540` |
| ✅ | D04 | MiniMax M3.1 Flash output: 32,768 | not the default model, but wrong; the sentence that invents it goes too | 🌐 [EX01](../../architecture/config_reference.md#chat-and-models) | `99a5e3135e` |
| ✅ | D05 | A model's output size needs no source | no more invented numbers | No limit is left | `99a5e3135e` |
| ✅ | D06 | OpenAI prompt limit 922,000, not recorded | avoids a refusal between 922,000 and 945,000 | 🌐 [EX01](../../architecture/config_reference.md#chat-and-models) | `d36d944c1a`, `6e2c41a48f` |
| ✅ | D07 | Two lists disagree: Gemini 4 Argon, GLM 5.3, Kimi K3, DeepSeek 4.1, Mistral Small 4 | DeepSeek 4.1 Flash is our default, so its number is checked first | 🌐 [EX01](../../architecture/config_reference.md#chat-and-models) | `99a5e3135e`, `214e16ade2`, `126f989e3a` |
| ✅ | D08 | Old metric converter: 10,000 series | nothing older runs | No limit is left | `1d609c6533` |
| ✅ | D09 | Tool image: 512 packages, 2,048 records | both counts are gone from the check in Continuous Integration | No limit is left | `cd5d9abd82` |

### Sentences that state a limit the code does not have

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | N01 | Ten sentences in tool texts, API docs and docs pages | fleets and people stop following a limit that is not there | No limit is left | `56b6c11ce4`, `d250b9823d` |
| ✅ | N02 | checkpoints.md says resume is off in both | matches D01 | No limit is left | `56b6c11ce4`, `d250b9823d` |

### Added while the work went on

| Done | Row | Before | Now | Where it is now | Commit |
|---|---|---|---|---|---|
| ✅ | E01 | A Python script worked out what a task publishes | Rust runs the `git` of the toolbox | No limit is left | `8d255a11db` |
| ✅ | E02 | A Python script started the browser and passed its connection on | The runner starts the browser; our program in the sandbox passes the connection on | No limit is left | `40c51a3e12`, `027bbe1dda` |
| ✅ | E03 | The daemon measured its own memory | Deleted; the collector may measure it later | No limit is left | `1d609c6533` |
| ✅ | E04 | Delta metrics and the converter for them | Every metric is a running total | No limit is left | `f019789c7b`, `1d609c6533` |
| ✅ | E05 | Highest accepted values on settings that nothing outside forces | Removed; a setting refuses only zero, a negative number, or what its type, Postgres, the operating system or a message cannot hold | No limit is left | `c52beab18f` |
| ✅ | E06 | A page between 1 MiB and 5 MiB was withheld whole | The model reads it up to its output limit | 🔒 [TL06](../../architecture/config_reference.md#tools-web-and-mcp-servers), 🔒 [TL14](../../architecture/config_reference.md#tools-web-and-mcp-servers) | `82dc033e54` |
| ✅ | E07 | Reply of an MCP server when registering: 2 MiB | The runner message, 32 MiB | 🔒 [TL21](../../architecture/config_reference.md#tools-web-and-mcp-servers) | `82dc033e54` |
| ✅ | E08 | A cut argument or output line had no mark | It ends with "…" | 🔒 [TL26](../../architecture/config_reference.md#tools-web-and-mcp-servers) | `8cf47cf1cc`, `d3845dc91f` |
| ✅ | E09 | Printed next-page commands that the server refused | Each printed command runs and keeps its filters | No limit is left | `8d0b1c9917`, `a6dbf7c16a` |
| ✅ | E10 | `fleet status` read the first page of fleets | It reads every fleet | No limit is left | `2ea75d8e3a` |

## Search for what was left

Read on Dec 26, 2026, on the whole tree, tests left out. The source rules `rust-limit` and `ts-limit` run on every commit through `make lint-source`, so the first two rows stay true.

| Searched for | Where | Found | What the finds are |
|---|---|---|---|
| A named or bare number that stops, cuts, delays or refuses | `rustd/`, `ui/packages/app/`, `cli/` | 0 without a row | 331 marked constants, rules and defaults; 21 numbers say why they are no limit |
| A row without a number in the code, or with another number | the configuration reference | 0 | `bun scripts/checks/limits.ts` compares both |
| The 259 old lines with a number that the plan quotes | the same files | 26 still there | None is an old limit: a schedule that now goes on, a default that moved to a setting, a number beside the changed line, or a model's own size from its provider's page |
| `candidate.py`, `launch.py` | `rustd/`, `deploy/` | 0 | Rust does both jobs. Other `python3` calls are test programs |
| `resident_memory`, delta metrics and their converter | `rustd/`, `deploy/` | 0 | Removed |
| `CHECK (… <= …)` | schema files | 0 | Lengths left in the schema are formats: a digest has 64 characters |
| `max_wake_queue_size`, `max_spans_per_run` | both settings files | 0 | Removed. A setting keeps a highest value only when Postgres, the operating system, a message or a provider holds no more |

## Every limit that remains

The [limits page](../../architecture/config_reference.md) holds the value, the reason and the source of each row.

| Mark | Row | Limit | Value | Section |
|---|---|---|---|---|
| 🔒 | CH01 | Length of one message, and of every other text a person or a fleet writes: a secret's value, an approval note, an answer, a schedule's message, a subagent's instructions | 1,048,576 characters; for a secret's stored value, bytes | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH02 | Times one model request is sent | 5 | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH03 | Times one reply stream is opened | 6 | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH04 | First wait before a request is sent again | 1,000 ms, doubling each time | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH05 | Longest wait a provider may ask for | 60 s | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH06 | Time to connect to a provider | 10 s; 30 s when `guffbolt-ai` is used on its own | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH07 | Silence before or during a reply | 300 s | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| 🔒 | CH08 | Size of one model reply, and of a provider's refusal | 32 MiB; 1 MiB | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH09 | Picture the model is shown | 2,048 pixels on the longest side and 5 MiB after scaling; at most 16,384 pixels a side and 128 MiB of pixels to open one | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH10 | Runs one turn may use | 3 | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH11 | Turns waiting across the whole deployment | 100,000, counted again every 1,000 turns or 5 s, and every 500 ms while refusing | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| ⚙️ | CH12 | Messages in one page of a chat | 25 when none is asked; 100 at most | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| 🌐 | EX01 | A model's window, longest prompt and longest reply | one entry per model, each with the page it was read from | [Chat and models](../../architecture/config_reference.md#chat-and-models) |
| 🔒 | CX01 | Share of the longest prompt a model takes at which older history is summarized | 90 percent | [Context and summaries](../../architecture/config_reference.md#context-and-summaries) |
| 🔒 | CX02 | Share of the window that input may use | 95 percent | [Context and summaries](../../architecture/config_reference.md#context-and-summaries) |
| 🔒 | CX03 | Newest messages kept word for word when the rest is summarized | 20,000 tokens, and always the last exchange | [Context and summaries](../../architecture/config_reference.md#context-and-summaries) |
| ⚙️ | CX05 | Chat history sent to one run | 32 MiB, read 100 turns at a time | [Context and summaries](../../architecture/config_reference.md#context-and-summaries) |
| ⚙️ | TL01 | A `git` command that names no time | 10 s | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL02 | Wait for a running command's output | 5 s when the model names none; 30 s at most | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL03 | Longest time a command may ask for | 2,147,483,647 ms, about 24.8 days | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL04 | Background processes one run keeps open | 64; the 8 newest are never closed to make room | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL05 | Records of ended processes, and process notices not yet read | 256; 1,024 | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL06 | Output the model reads back from a command, a process check, a process notice or a browser page | 10,000 tokens, counted as 40,000 bytes; for a command the model may ask for more, up to TL07 | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL07 | Unread output kept from one running command | 512 KiB from its start and 512 KiB from its end | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL08 | Time to stop a command | 2 s to end, 2 s for its last output, 1 s to answer; 5 s for everything a stopped run still has open | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL09 | One call into a sandbox | 30 s | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL10 | One file read | 8 MiB, and 2,000 lines when the model names none | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL11 | One message between the runner and a sandbox | 64 MiB, the same at both ends | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL12 | Results one listing or search returns | 4,096 names in a listing. When the model names no number: `ls` 500, `find` 1,000, `grep` 100 lines of 500 characters, a tool search 8 tools, a memory lookup 5 entries | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL13 | Output and input waiting between a process and the runner | 64 pieces of output, about 1 MiB; 16 writes | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL14 | Body of a web page or an HTTP reply | 5 MiB read; the model is shown the part TL06 allows | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL15 | Time for one web fetch or HTTP call | 30 s in all, 10 s of it to connect | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL16 | Redirects followed | 20 | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL17 | Memory to mask secrets in redirect addresses | 10 MiB | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL18 | Web search | 20 results; 12 s in all | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL19 | One call to an MCP server's tool | 300 s | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL20 | Time for an MCP server to start and list its tools (connected concurrently) | 30 s, in a run and when you test it | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL21 | Reply an MCP server may give when you test it | 32 MiB | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🌐 | TL22 | Name of an MCP server's tool, server name included (hashed when longer) | 64 characters | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL23 | Short name of an MCP server | 64 characters | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | TL24 | Longest `sleep` | 12 hours | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL25 | Browser screenshot | 8 MiB | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| 🔒 | TL26 | Short record of a tool call on a chat row | arguments 2,048 bytes and each text in them 256; output 5 lines or 1,024 bytes from each end | [Tools, web and MCP servers](../../architecture/config_reference.md#tools-web-and-mcp-servers) |
| ⚙️ | ME01 | Time for one memory lookup, and inline retries | 12 s; 1 inline retry | [Memory](../../architecture/config_reference.md#memory) |
| ⚙️ | ME02 | Time for one call that draws memories from a finished turn | 120 s | [Memory](../../architecture/config_reference.md#memory) |
| 🔒 | ME04 | Pause after the memory provider refuses the key or reports no credit, and the part of its error that is read | 5 minutes; 1 MiB | [Memory](../../architecture/config_reference.md#memory) |
| 🌐 | ME05 | What the search for related facts reads of a finished turn, and the size of the request that draws new ones | the first 8,192 bytes; 272,000 bytes, where the whole turn comes first and related facts fill the rest | [Memory](../../architecture/config_reference.md#memory) |
| 🔒 | ME06 | Memory loaded into a new run | 256 KiB of the fleet's own entries, then 64 KiB of entries the workspace shares | [Memory](../../architecture/config_reference.md#memory) |
| 🔒 | ME07 | Key or category of one memory | 2,668 bytes | [Memory](../../architecture/config_reference.md#memory) |
| 🌐 | EX02 | Distinct words in one memory | 1 MiB, positions included | [Memory](../../architecture/config_reference.md#memory) |
| 🌐 | EX03 | Numbers in one memory's embedding | 1,536 | [Memory](../../architecture/config_reference.md#memory) |
| ⚙️ | DT01 | One call to the model that checks the goal | 300 s, 3 s of it to connect | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| 🔒 | DT02 | Times one goal check is sent | 5 | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| 🔒 | DT03 | One goal check, every send and wait included | 300 s | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| ⚙️ | EX16 | How sure the checking model must be, as a share of 10,000 | 9,500 for each finish line; 8,000 and 7,000 to go on; 8,500 and 7,500 to wait | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| ⚙️ | DT05 | One slice of a task | 10 minutes of work, then 5 minutes for the goal check and 2 minutes for the hand-off | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| ⚙️ | DT06 | One step against GitHub or storage | 30 s; one GitHub read 10 s, one write 90 s (DT09), and a 32 MiB reply | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| 🔒 | DT07 | Waits when GitHub does not answer or limits us | 2 s doubling to 60 s, with no last try; 300 s when GitHub limits us and names no time | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| 🔒 | DT08 | Looks at a pull request whose checks have not reported | after 60 s, then 5, 15 and every 30 minutes (no empty-check cutoff) | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| 🔒 | DT09 | Time to use a permit to publish | 90 s | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| 🔒 | DT10 | Content one publication carries, and its validation command | 32 MiB of changed files; the command may use all the time its run has left | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| ⚙️ | DT11 | Text of a task | title: CH01; objective and each later message: 32 MiB; one task action in each call | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| 🌐 | EX04 | Evidence the checking model reads | 32,000 tokens, counted as 128,000 bytes | [Durable tasks and the goal check](../../architecture/config_reference.md#durable-tasks-and-the-goal-check) |
| ⚙️ | SA01 | Subagents one chat keeps open, all levels together | 8 | [Subagents](../../architecture/config_reference.md#subagents) |
| ⚙️ | SA02 | How deep subagents may start their own | 2 levels | [Subagents](../../architecture/config_reference.md#subagents) |
| ⚙️ | SA03 | Wait for a subagent | 30 s when the parent names none; 3,600 s at most | [Subagents](../../architecture/config_reference.md#subagents) |
| 🔒 | SA04 | Changes a subagent hands back to its parent | 256 KiB of patch; 32 waiting for one parent; 30 s for each `git` step | [Subagents](../../architecture/config_reference.md#subagents) |
| 🔒 | SC01 | Spread added to the firing time of a recurring schedule | up to 60 s, and at most a quarter of its interval | [Schedules and timers](../../architecture/config_reference.md#schedules-and-timers) |
| 🔒 | SC02 | Timers one daemon starts in a pass, and how long it may hold them | 64; 30 s | [Schedules and timers](../../architecture/config_reference.md#schedules-and-timers) |
| 🔒 | FS01 | One file attached to a message, and all files of that message together | 20 MiB; 32 MiB | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| 🔒 | FS02 | Name of an attached file inside the sandbox | 255 bytes | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| 🔒 | FS03 | Headers around each attached file | 64 KiB | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| 🌐 | FS04 | One file a fleet delivers | 10,000 parts of just under 32 MiB, about 312 GiB | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| 🔒 | FS05 | Link to a delivered file | 2,668 bytes, and 255 for each folder or file name | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | FS06 | New bytes in one save | 16 GiB for a turn, 16 GiB for a task's base, 1 GiB for each later save of a task | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| 🔒 | FS07 | Pieces a save travels in | 8 MiB a piece; small files packed 4 MiB at a time; a file list page of 1 MiB for a task and 512 KiB for a turn; 256 pieces in one request | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| 🔒 | FS08 | A path in a save or a publication, and links followed inside a save | 4,096 bytes; 40 links | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | FS09 | Build cache kept with a task's save | 536,870,912 bytes (512 MiB) and 200,000 files | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | FS10 | How long saves and undelivered files are kept | 7 days after a turn settles; 7 days after a task ends; the newest 3 saves of a running task and 2 of a running turn | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | FS11 | Time for all uploads or downloads of one save | 15 minutes | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | FS12 | Life of a signed storage link | 5 minutes to start a piece; for an attached file, 1 hour more than FS11 allows, which is 75 minutes | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | FS13 | Hold on a save while it is restored, and life of an upload that never finished | hold: 2 minutes for a turn, 30 minutes for a task; unfinished uploads: 60 minutes | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | FS14 | Saves and restores one runner works on at once | 2, each with 4 uploads and 8 downloads | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| 🔒 | FS15 | One storage request | from a runner 60 s, 5 s to connect; from the daemon 300 s to connect and 300 s idle read timeout, sent once | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | FS16 | Objects deleted in one storage call | 256 | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| 🔒 | FS17 | Reading a repository | a download slower than 1,024 bytes a second for 30 s is ended; the list of tracked files gets 10 s and 32 MiB | [Files, uploads and saves](../../architecture/config_reference.md#files-uploads-and-saves) |
| ⚙️ | RN01 | Memory of one sandbox | 2,048 MiB, a quarter of it for shared memory | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN02 | Disk of one sandbox | 4,096 MiB | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN03 | Processor share of one sandbox | 2,000 millicores, which is 2 cores | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN04 | Processes and threads in one sandbox | 512 | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN05 | Disk speed of one sandbox | 200 MiB a second to read and as much to write | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN06 | Time for a sandbox to start, and for a parked one to answer | 10 s; 2 s | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN07 | How far one host is shared | memory promised 4 times over, disk 8 times; 4 sandboxes started ahead; 64 MiB of memory and 256 MiB of write cache set aside for each | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN08 | How long an idle sandbox is kept for the next message | 600 s | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN09 | Runs one host works on at once | 1 until you set it; our own hosts are given 64 | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN10 | Silence after which a runner has lost its runs | 45 s | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN11 | Time between two heartbeats of a runner | 15 s | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN12 | Silence after which a runner is shown offline | 135 s, three times RN10 | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN13 | Healthy time before a troubled runner gets work again | 45 s; both deployments set 30 | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN14 | A runner's call to the daemon | 5 sends, 250 ms to 30,000 ms apart, 20 s each | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN15 | Live activity a runner holds while the daemon is busy | 4 batches of 64 KiB, sent every 250 ms; 5 s to send the last ones; 500 ms for a progress note | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN16 | One message between a runner and the daemon | 32 MiB for work and reports; 2 MiB for control | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN17 | Runner messages waiting in one daemon | 16 MiB of control and 64 MiB of work; 256 requests from one runner, of which 8 reports and 16 progress notes | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| 🔒 | RN18 | Times of the runner link | an answer 5 s; idle 30 s; connecting 2 s over HTTP/3 and 2 s over HTTP/2; opening 3 s; the whole recovery 7 s; the secure handshake 5 s | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN19 | One network packet to a runner | 1,232 bytes | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| 🔒 | RN20 | Sandbox networks on one host | 254 | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| 🔒 | RN21 | Time a stopping runner gives its open runs | 275 s (keeps closing heartbeats alive while draining) | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| 🔒 | RN22 | Waits on the host's kernel | 200 looks to freeze or thaw a sandbox, 400 and 1,000 looks for its processes to end, all 5 ms apart; 0.2 s to remove their group; 2.5 s and 7 more tries for a disk device; 16 leftover mounts | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN24 | Waiting turns looked at in one assignment pass | 64 | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | RN25 | Assignments worked on at once after a wake link restart, and longest wait to restore a bus subscription | 8; 5 s | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| 🔒 | EX05 | A runner service that is told to stop | 300 s, then it is killed; a runner whose token was refused is never restarted | [Sandboxes and runners](../../architecture/config_reference.md#sandboxes-and-runners) |
| ⚙️ | DM01 | Requests one daemon serves at once | 256 | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| ⚙️ | DM02 | Live streams one daemon holds open | 256 | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| ⚙️ | DM03 | Size of one request | 1 MiB; 12,599,296 bytes for a route that carries text (CH01); 32 MiB for a message with files and for a runner's routes | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| ⚙️ | DM04 | Time to send a request, and size of its headers | 300 s for the headers and then 300 s for the body; 16 KiB of headers | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| ⚙️ | DM05 | Rows in one page of a list | 50 when none is asked; 100 at most | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| 🔒 | DM06 | Silence on a live stream | a keep-alive every 15 s | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| ⚙️ | DM07 | Fleets told of one change at once, and messages held for a slow reader | 16; 4,096 | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| ⚙️ | DM08 | Stopping a daemon | 15 s for open requests; 10 s shared budget for background work; 8 s to send the last telemetry; 2 s for stuck work (27 s total inside DP01's 30 s) | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| 🔒 | DM09 | Answer of Postgres and the bus to a health check | 2 s | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| 🔒 | DM10 | Values in one message from an AI app | 19,686 | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| 🔒 | DM11 | A value used only to find something | page cursor 4,096 bytes; event type 64; time in a billing filter 64; a `since` further back than 365,000 days reads as that | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| 🔒 | DM12 | Short names | fleet, secret, provider and bus namespace 64 bytes; restricted resource 128; 3 tries at a workspace name before falling back to its UUID suffix | [Daemon, requests and live streams](../../architecture/config_reference.md#daemon-requests-and-live-streams) |
| ⚙️ | DB01 | Database connections of one daemon | 20, which is 80 shared by 4 daemons; both deployments set 100 for requests and 1 for migrations | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| ⚙️ | DB02 | Connections kept open when idle | 1 in 4 of DB01, and at least 1; both deployments set 1 for requests and 0 for migrations | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| ⚙️ | DB03 | Wait for a free connection | 5 s | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| ⚙️ | DB04 | Time to connect to Postgres | 10 s | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| ⚙️ | DB05 | Life of a connection | closed after 10 minutes idle; replaced after 30 minutes; tested after 1,000 ms of idleness | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| ⚙️ | DB06 | Wait for the migration lock | 30 tries, 1,000 ms apart | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| 🔒 | DB07 | One database statement, its wait for a row lock, and one read of a task list | 5 s; 2 s; 5 s with the wait for a connection | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| 🔒 | DB08 | One message on the bus, and the times around it | 128 KiB: 64 KiB of text in a 64 KiB envelope; 250 ms to send; 5 s to connect; 2 s of messages counted as missed after a break, for 4,096 fleets | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| ⚙️ | DB09 | Fleets waiting in a daemon's wake-up queue | 1,024 | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| 🔒 | DB10 | Text Postgres keeps in an index | 2,668 bytes for a workspace name, an API key's name, a registered subagent type name, a trigger's source and a repository; 2,676 for a runner host or a goal-check revision; 2,647 for a send's retry key; 2,595 for a model's identifier | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| 🌐 | EX06 | A whole number in a database column | 2,147,483,647 for a count, 9,223,372,036,854,775,807 for bytes and money | [Database and bus](../../architecture/config_reference.md#database-and-bus) |
| ⚙️ | AU01 | Life of a link that connects an outside app | 10 minutes | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| ⚙️ | AU02 | One call to the identity provider, and one fetch of its signing keys | 5 s; 5 s | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| ⚙️ | AU03 | Age of the signing keys the daemon trusts | 6 hours; 15 minutes longer while the provider is down; fetched at most every 30 s | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| 🔒 | AU04 | Age of a person's permissions and of an API key's check | 1 minute, and 15 minutes while the provider is down; 60 s | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| 🔒 | AU05 | Reply read from the identity provider, a webhook's key set or the notification service | 1 MiB | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| 🔒 | AU06 | Signing key the daemon accepts | 256 to 1,024 bytes, which is 2,048 to 8,192 bits | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| ⚙️ | AU07 | Life of an outside app's token | a GitHub App token 60 minutes; 5 minutes when an app names none; renewed 1 minute early by the daemon and 30 s early by a runner; a GitHub App's proof 10 minutes | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| ⚙️ | AU08 | Tokens and model keys held in memory | 8,192 tokens; 1,024 platform keys, each for 5 minutes | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| ⚙️ | AU09 | Life of an invitation, and of the retry key of a fleet's creation | 7 days; 24 hours | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| 🔒 | AU10 | Email address of an invited person | 254 bytes | [Sign-in and secrets](../../architecture/config_reference.md#sign-in-and-secrets) |
| 🔒 | CN01 | Age of a signed webhook | 300 s | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| 🔒 | CN02 | Fetching the keys that prove a webhook | 4 s; at most every 30 s; kept 6 hours, for 16 senders | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| ⚙️ | CN03 | Tries to post one answer to an outside app | 3, with waits of 200 ms to 800 ms | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| ⚙️ | CN04 | Time for one post, and answers waiting for one place | 5 s; 8 posts at once; 32 answers waiting; 30 s before another daemon takes over a stopped one's answer | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| ⚙️ | CN05 | Looking for an answer that was already posted | 3 s; 100 comments a page, and 200 messages in Slack | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| ⚙️ | CN06 | Reading the Slack thread around a mention | 1,500 ms, 200 messages a page | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| 🌐 | CN07 | Text of one Slack message | 40,000 characters (longer replies split cleanly across consecutive threaded messages) | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| ⚙️ | CN08 | Other calls to outside apps | an email 10 s; a token exchange 10 s; registering a webhook 4 s; a push notification 12 s and the check of its key 10 s; a fleet's own message 12 s | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| 🔒 | CN09 | Identifiers an outside app gives us | Slack channel 80 Unicode characters; GitHub repository owner or name 100 bytes; GitHub installation 20 digits; app account 256 bytes; an app's error code 64 | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| 🔒 | CN11 | Slack channels one fleet answers in | 1 | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| 🔒 | CN12 | Container registry a runner may use | 259 bytes | [Apps and webhooks](../../architecture/config_reference.md#apps-and-webhooks) |
| 🔒 | BL01 | Credit needed to run | above zero; a run is priced at 100 input and 100 output tokens before it starts | [Billing](../../architecture/config_reference.md#billing) |
| ⚙️ | BL02 | Model prices held in memory | 1,024 | [Billing](../../architecture/config_reference.md#billing) |
| ⚙️ | TE01 | Runners that get their own metric series | 4,096 | [Telemetry](../../architecture/config_reference.md#telemetry) |
| ⚙️ | TE02 | How often telemetry is sent | metrics every 60 s; traces every 5 s; logs every 1 s | [Telemetry](../../architecture/config_reference.md#telemetry) |
| ⚙️ | TE03 | Time for one send | 10 s | [Telemetry](../../architecture/config_reference.md#telemetry) |
| ⚙️ | TE04 | Traces and logs waiting to be sent | 2,048 of each, 512 in one send; one runner adds at most 128 trace entries a second | [Telemetry](../../architecture/config_reference.md#telemetry) |
| 🔒 | TE05 | Usage events from the app and the command line | the app holds 20 and sends traces within 10 s; the command line gives a send 1 s, waits 250 ms to spot an AI tool, and keeps trace files 7 days | [Telemetry](../../architecture/config_reference.md#telemetry) |
| 🔒 | EX07 | Telemetry waiting for Grafana | 1,000 batches in memory; on a runner host, given up after 300 s | [Telemetry](../../architecture/config_reference.md#telemetry) |
| 🔒 | AP01 | Request the app passes on for you | 12,599,296 bytes with text; 32 MiB with files | [App](../../architecture/config_reference.md#app) |
| 🔒 | AP02 | One live stream through the app's host | 240 s, then a new one | [App](../../architecture/config_reference.md#app) |
| 🔒 | AP03 | Silence on a live stream | 45 s | [App](../../architecture/config_reference.md#app) |
| 🔒 | AP04 | How fast the app tries again | a stream: 1 s to 15 s apart five times, then every 30 s; a server may ask for 60 s; a failed page: 3, 6 and 12 s, then every 30 s; a finished reply: every 5 s, or 60 s after a refusal | [App](../../architecture/config_reference.md#app) |
| 🔒 | AP05 | Live stream of a chat you left | 30 s | [App](../../architecture/config_reference.md#app) |
| 🔒 | AP06 | Time a non-error notice stays on the page | 8 s for info and success notices, held while hovered or focused; destructive error notices stay until dismissed | [App](../../architecture/config_reference.md#app) |
| 🔒 | AP07 | What the browser remembers of a message you dismissed | 24 hours | [App](../../architecture/config_reference.md#app) |
| 🔒 | AP08 | Your open sessions in one page | 50 | [App](../../architecture/config_reference.md#app) |
| 🔒 | AP09 | Initial fast-poll window for a new account after sign-up (steady 30 s background polling continues after) | 90 s | [App](../../architecture/config_reference.md#app) |
| 🌐 | EX08 | One reply from the app's host, streamed or not | 300 s; 800 s for a file download, the most our plan allows | [App](../../architecture/config_reference.md#app) |
| 🌐 | EX09 | One request to the app's host | 4.5 MB | [App](../../architecture/config_reference.md#app) |
| 🌐 | EX10 | A sign-in cookie | about 1 minute | [App](../../architecture/config_reference.md#app) |
| 🔒 | CL01 | Wait for the live reply to open before a message is sent | 10 s | [Command line](../../architecture/config_reference.md#command-line) |
| 🔒 | CL02 | Silence on a live reply | 45 s | [Command line](../../architecture/config_reference.md#command-line) |
| 🔒 | CL03 | Signing in | one request 15 s and a 1 MiB reply; the local page's connection 30 s | [Command line](../../architecture/config_reference.md#command-line) |
| 🔒 | CL04 | Wait for another command that is saving credentials | 30 s; dead process locks are reclaimed immediately and stale locks older than 30 s are broken | [Command line](../../architecture/config_reference.md#command-line) |
| 🔒 | CL05 | Longest wait the command line accepts from a 429 Retry-After header | 60 s | [Command line](../../architecture/config_reference.md#command-line) |
| 🔒 | DP01 | Time a daemon gets to stop before its host kills it | 30 s | [Deployment](../../architecture/config_reference.md#deployment) |
| 🔒 | DP02 | Health check of a machine | a daemon every 15 s, 5 s to answer, 30 s after start; the bus every 10 s, 2 s, 5 s; a collector every 15 s, 5 s, 20 s | [Deployment](../../architecture/config_reference.md#deployment) |
| 🔒 | DP03 | Memory of one machine | a daemon 4 GB; the bus 512 MB; a collector 512 MB; the tunnel 256 MB | [Deployment](../../architecture/config_reference.md#deployment) |
| 🌐 | EX11 | First byte of a reply from the API | 125 s | [Deployment](../../architecture/config_reference.md#deployment) |
| 🌐 | EX12 | One request to the API | 100 MB on the Free and Pro plans, 200 MB on Business | [Deployment](../../architecture/config_reference.md#deployment) |
| 🔒 | EX13 | Machines in production | 3 daemons, 2 for the bus, 2 collectors | [Deployment](../../architecture/config_reference.md#deployment) |
| 🔒 | EX14 | Size of the tool image a sandbox mounts | 500 MB | [Deployment](../../architecture/config_reference.md#deployment) |
| 🌐 | EX15 | Connections of a self-hosted Postgres | the image's own default, 100 | [Deployment](../../architecture/config_reference.md#deployment) |

## Follow-up audit changes (pull request 965)

A second review of the remaining rows removed more invented caps and fixed limit bugs.
The product now handles those limits automatically instead of refusing or dropping work.

- **Removed caps:** `EMPTY_CHECKS_MAX_PROBES` is gone, so DT08 no longer blocks pull requests with pending checks. `RN23` (`BUILD_AFTER_ANSWER`) is gone; an unfinished sandbox build cancels immediately when a turn ends. `TL17` drops `TARGET_MAX_BYTES = 8,192` while keeping `MASK_MATCHER_BYTES = 10 MiB`. The 50-repository caps (`MAX_INITIAL_REPOSITORIES`, `MAX_FLEET_REPOSITORIES`, `MAX_REPO_PAGES`) are gone across wire, daemon, GitHub listing, and app picker.
- **Aligned ceilings:** `DM12` keeps `GENERATED_ATTEMPTS = 3`, then appends the workspace UUID tail instead of failing. `CN09` tightens `MAX_INSTALLATION_ID_LEN` from `32` to `20` digits for unsigned 64-bit identifiers and keeps `MAX_ACCOUNT_ID_BYTES = 256`. `DB10` moves unindexed model `display_name` and subagent `display_name`, `role`, and `model` fields to `CH01`. `TL18` raises web search to `20` results, matching Parallel's ceiling. `TL23` raises MCP server short names to `64` characters, matching `DM12`. `ME04` reads up to `1 MiB` (`AU05`) of memory provider errors.
- **Shutdown and runtime reliability:** `DM08` shares one `10 s` shutdown deadline across all supervisor handles so total daemon stop stays inside `DP01` (`30 s`). `RN21` raises runner shutdown grace to `275 s` inside `EX05` (`300 s`), keeping closing heartbeats, teardown headroom, and durable task captures alive. `FS15` gives the daemon storage client a `300 s` connect and idle read timeout so active transfers finish. `CN07` splits escaped Slack replies over `40,000` characters cleanly across consecutive threaded messages. `TL20` connects all MCP servers concurrently. `TL22` hashes long MCP tool names stably instead of colliding on truncation. `DT02` retries transient `429` and `5xx` goal-check answers without retrying egress refusals. `afr_guest_client` routes abandon-kills through an unbounded priority channel so they are never dropped.
- **App and command line:** `AP06` keeps destructive error notices on screen with a dismiss button until closed. `AP09` continues steady `30 s` background polling after the `90 s` slow-setup banner. `FleetSettings` reconciles `412` conflicts across every editable field, not only `name`. The app and command line retry `429 UZ-API-001` once after `Retry-After` for safe reads and idempotent writes carrying `operation_id`. `CL04` writes the owner process ID to the lockfile, reclaims dead locks immediately, and aligns wait and staleness to `30 s`. Command-line list commands walk `100`-row pages (`DM05`) when `--limit` exceeds one page.

89 rows can be set in a file, 84 are fixed in the code, and 15 come from outside `agentsfleet`.
