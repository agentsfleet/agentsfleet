# AFT UI Audit review

## Independent review instructions

Review the Fleet Conversation UI, `docs/human_app.html`, and `.agents/skills/aft-ui-audit/` read-only against the approved baseline (`9df002bb72703f8edc4c0e14df0d86dfed0bf1a9`, SHA-256 `963f0e6154df5680b39eb3e3634f68bb5a75c2a1abdb10ed1e690a337dcb8821`). Do not modify the application, reference HTML, or source fixtures to make comparisons pass.

1. Run the skill tests, typecheck, and `--inventory`. Confirm exact SHA-256 match and 3 sidebar fleets (`Restore and verify`, `Chat outcomes`, `Tool walkthrough`). Verify 126 original routes, 77 walkthrough cases in 5 chapters (63 visible tools, 10 restore examples, 4 private memory), and 39/39 Guffbolt built-ins.
2. Run `--local` across dark and light themes at `1440×900`, `390×844`, and `320×844` (plus `--workflows` and `make test-unit-app`). Inspect actual screenshots and JSON results.
3. Verify the three-tier error model:
   - **Tier 1 (self-corrected):** Processed turns and later successful same-tool calls clear red styling across tool groups. Collapsed headlines stay neutral or successful with crisp checkmarks; drawers show warm amber details.
   - **Tier 2 (needs attention):** Pending approvals, questions, cancellations, nonfatal policy refusals, and `"Question expired — reply to continue"` render in warm amber (`#dfb698` dark / `#86512e` light). Clicking `Reply in chat` returns focus to the composer and preserves its draft.
   - **Tier 3 (unresolved failure):** Red (`#ffb6bb` dark / `#953c49` light) is reserved for the latest unresolved `fleet_error`. Confirmed retries demote earlier failures to a muted row; repeated message text alone is not retry evidence.
4. Verify `"search web"` + `Enter` -> `Replay search` (`Sending… → Queued → Working → Thinking` only with reasoning -> concrete tool). Open the receipt, check input/result, follow the citation, and verify private memory concealment across all 4 memory tools.
5. Verify Markdown fidelity (`FleetMarkdown.tsx`) across streaming, settled, and history reload. Check nested lists, spacing, bold, italics, inline code, tables, blockquotes, fenced code, checklists, and literal commands/logs/JSON. Check `⌘K` (macOS) / `Ctrl K` (elsewhere), 32 px usage ring (`1.5 px` stroke, `7 px` diamond), mobile Usage menu, and exhausted credits.
6. Separate visual fixture replay and React rendering from live tool runs. Never claim a live run passed without a matching live event, arguments, result, and turn status. Mark unavailable live checks `BLOCKED` or `UNVERIFIED` with exact missing prerequisites.

Return findings in descending severity with file/line or route, expected versus observed results, screenshot evidence paths, reproduction command, and ship/hold recommendation.
