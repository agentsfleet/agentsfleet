# AFT UI Audit review

## Independent review instructions

Review the Fleet Conversation UI, `docs/human_app.html`, and `.agents/skills/aft-ui-audit/` read-only against the approved baseline (`a21fee44533751bdd8787abfa525039d2f1a3a27`, SHA-256 `429d6041b723e3d30cec5520ac8fd4c0b335d957c4086313fad0410f17e4bce8`). Do not modify the application, reference HTML, or source fixtures to make comparisons pass.

1. Run the skill tests, typecheck, and `--inventory`. Confirm exact SHA-256 match and 3 sidebar fleets (`Restore and verify`, `Chat outcomes`, `Tool walkthrough`). Verify 120 original routes, 71 walkthrough cases in 5 chapters (57 visible tools, 10 restore examples, 4 private memory), and 39/39 Guffbolt built-ins.
2. Run `--local` across dark and light themes at `1440×900`, `390×844`, and `320×844` (plus `--workflows` and `make test-unit-app`). Inspect actual screenshots and JSON results.
3. Verify the three-tier error model:
   - **Tier 1 (self-corrected):** Processed turns and later successful same-tool calls clear red styling across tool groups. Collapsed headlines stay neutral or successful with crisp checkmarks; drawers show warm amber details.
   - **Tier 2 (needs attention):** Pending statuses, cancellations, and nonfatal refusals use warm amber (`#dfb698` dark / `#86512e` light). Check that question and approval prompts stay neutral. A question waits however old it is, and no text calls one expired. Its starters return focus to the composer.
   - **Tier 3 (unresolved failure):** Use red (`#ffb6bb` dark / `#953c49` light) for exact unresolved tool failures and the current `fleet_error`. Confirmed retries demote earlier failures to a muted row; repeated message text alone is not retry evidence.
4. Verify `"search web"` + `Enter` -> `Replay search` (`Sending… → Queued → Working → Thinking` only with reasoning -> concrete tool). Open the receipt, check input/result, follow the citation, and verify private memory concealment across all 4 memory tools.
5. Verify Markdown fidelity (`FleetMarkdown.tsx`) across streaming, settled, and history reload. Check nested lists, spacing, bold, italics, inline code, tables, blockquotes, fenced code, checklists, and literal commands/logs/JSON. Check `⌘K` (macOS) / `Ctrl K` (elsewhere), 32 px usage ring (`1.5 px` stroke, `7 px` diamond), mobile Usage menu, and exhausted credits.
6. Separate visual fixture replay and React rendering from live tool runs. Never claim a live run passed without a matching live event, arguments, result, and turn status. Mark unavailable live checks `BLOCKED` or `UNVERIFIED` with exact missing prerequisites.

Return findings in descending severity with file/line or route, expected versus observed results, screenshot evidence paths, reproduction command, and ship/hold recommendation.
