# AFT UI Audit review

## Independent review instructions

Review the Fleet Conversation UI, `docs/human_app.html`, and `.agents/skills/aft-ui-audit/` read-only against the approved baseline (`9df002bb72703f8edc4c0e14df0d86dfed0bf1a9`, SHA-256 `963f0e6154df5680b39eb3e3634f68bb5a75c2a1abdb10ed1e690a337dcb8821`). Do not modify the application, reference HTML, or source fixtures to make comparisons pass.

1. Run the skill tests, typecheck, and inventory check (`--inventory`). Confirm exact SHA-256 match, 3 consolidated sidebar fleets (`Restore and verify`, `Chat outcomes`, `Tool walkthrough`), 126 preserved original routes, 77 walkthrough cases across 5 chapters (63 distinct visible tools, 10 restore examples, 4 private memory cases), and 0 missing Guffbolt built-in tools (39/39 covered).
2. Run `--local` across dark and light themes at `1440×900`, `390×844`, and `320×844` (plus `--workflows` and `make test-unit-app`). Inspect actual screenshots and JSON results.
3. Verify the three-tier error model:
   - Tier 1 (self-corrected): processed turns and later successful same-tool calls clear red failure styling across tool groups, keep neutral/successful collapsed headlines with crisp checkmarks, and show warm amber details inside drawers.
   - Tier 2 (needs attention): pending approvals, pending questions, cancellations, nonfatal policy refusals, and `"Question expired — reply to continue"` render in warm amber (`#dfb698` dark / `#86512e` light); clicking `Reply in chat` on an expired question returns focus to the composer and preserves its draft.
   - Tier 3 (unresolved failure): red (`#ffb6bb` dark / `#953c49` light) is reserved for the latest unresolved `fleet_error`; confirmed successful retries demote earlier failures to a muted row (repeated message text alone is not retry evidence).
4. Verify `"search web"` + `Enter` -> `Replay search` (`Sending… → Queued → Working → Thinking` only with reasoning event -> concrete tool) -> open receipt -> input/result -> citation link, plus private memory concealment across all 4 memory tools.
5. Verify Markdown fidelity (`FleetMarkdown.tsx`) across streaming, settled, and history reload (nested lists, spacing, bold, italics, inline code, tables, blockquotes, fenced code, checklists, literal commands/logs/JSON), `⌘K` (macOS) / `Ctrl K` (other desktop), 32 px usage ring (`1.5 px` stroke, `7 px` diamond), mobile Usage menu, and exhausted-credit state.
6. Separate visual fixture replay and React rendering from live tool execution: never claim live execution passed without a matching live event, arguments, result, and turn status in an authorized workspace. Mark unavailable live checks `BLOCKED` or `UNVERIFIED` with exact missing prerequisites.

Return findings in descending severity with file/line or route, expected versus observed results, screenshot evidence paths, reproduction command, and ship/hold recommendation.
