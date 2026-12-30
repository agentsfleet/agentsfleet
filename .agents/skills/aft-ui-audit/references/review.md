# AFT UI Audit review

## Independent review instructions

Review the Fleet Conversation UI, `docs/human_app.html` and `.agents/skills/aft-ui-audit/` read-only. The reference is the page as it is in your checkout. Do not modify the application, reference HTML, or source fixtures to make comparisons pass.

1. Run the skill tests, typecheck, and `--inventory`. Confirm that it reports no issue: every recorded example is reachable, and every shipped tool has one. Open the page and check the fleets it lists against the sidebar.
2. Run `--local --workflows` across dark and light themes at `1440×900`, `390×844`, and `320×844`, plus `--local --width 375` (covering the 8-cell AI app setup and OAuth consent matrix and all 69 offline basic-app Playwright specs). Inspect actual screenshots and JSON results.
3. Verify the three-tier error model:
   - **Tier 1 (self-corrected):** Processed turns and later successful same-tool calls clear red styling across tool groups. Collapsed headlines stay neutral or successful with crisp checkmarks; drawers show warm amber details.
   - **Tier 2 (needs attention):** Pending statuses, cancellations, and nonfatal refusals use warm amber (the page's `--attention` color). Check that question and approval prompts stay neutral.
   - **Tier 3 (unresolved failure):** Use red (the page's `--fleet-failure` color) for exact unresolved tool failures and the current `fleet_error`. Confirmed retries demote earlier failures to a muted row; repeated message text alone is not retry evidence.
4. Check that a question waits however old it is, and that no text calls one expired. Its starters return focus to the composer.
5. Verify `"search web"` + `Enter` -> `Replay search` (`Sending… → Queued → Working → Thinking` only with reasoning -> concrete tool). Open the receipt, check input/result, follow the citation, and verify private memory concealment across every memory tool.
6. Verify Markdown fidelity (`FleetMarkdown.tsx`) across streaming, settled, and history reload. Check nested lists, spacing, bold, italics, inline code, tables, blockquotes, fenced code, checklists, and literal commands/logs/JSON. Check `⌘K` (macOS) / `Ctrl K` (elsewhere), 32 px usage ring (`1.5 px` stroke, `7 px` diamond), mobile Usage menu, and exhausted credits.
7. Separate visual fixture replay and React rendering from live tool runs. Never claim a live run passed without a matching live event, arguments, result, and turn status. Mark unavailable live checks `BLOCKED` or `UNVERIFIED` with exact missing prerequisites.
8. Confirm the **Pre-Readiness Gate** alongside `deploy-dev.yml` (`qa`, `acceptance-e2e`, `acceptance-cli`): `aft-ui-audit` touches neither `AGENTSFLEET_STATE_DIR` nor single-tenant `O-04` organization integrations, so another agent can run `aft-readiness` in parallel once the gate reports `READY FOR AFT-READINESS`.

Return findings in descending severity with file/line or route, expected versus observed results, screenshot evidence paths, reproduction command, and ship/hold recommendation.
