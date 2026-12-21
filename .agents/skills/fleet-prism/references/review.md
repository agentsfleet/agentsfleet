# Fleet Prism review

## Original request

> Now if you were to give me a prompt to create a skill to test exactly all the human_app.html Fleet Conversation so indy can compare later with the exact fleet names, then give me that  prompt.

The follow-up asks for the implemented skill, a full UI review, and a single PR. The user chose a new name for the skill. The original [creation brief](original-brief.md) is preserved as input, including the earlier proposed name. Use Fleet Prism for this review.

## Prompt for Fable 5.2 in local Claude Code

Review the UI, HTML reference and Fleet Prism changes on this PR as an independent reviewer. Keep the review read-only. Start with the diff against the merge base and read `.agents/skills/fleet-prism/SKILL.md` and its original brief. Identify existing branch changes separately. Do not modify the checkout, push, approve, merge, sign in or contact external services.

Run the skill's tests, inventory, exact-name replays and saved-baseline comparison. Run the local matrix with `--workflows` and inspect actual screenshots and JSON, including incomplete cases. Check all ten sidebar names, 126 primary cases, 77 audit repeats and the separate audit home. Check whether the target is a matching app state, an HTML-only check, a synthetic receipt or a human checkpoint. Identify missing coverage, unstable comparisons, false passes, credential risks or hidden payload exposure. Compare the exact same viewport, theme, typography, keyboard focus and disclosure state.

Verify the following from the user's UI request.

- A shell probe followed by a successful command has a neutral summary and an amber exit code. Check both live and saved rows. Test an all-failed group, a failed final command, a runner failure without an exit code, and a failed publish or access request after a retry.
- Waiting, sleeping and recorded turns use the right sentence, badge and history behavior. Check Timer, Subagent and “The run expired”.
- Verify the Pushover phone setup copy in Integrations. Check purple questions in both themes, editable reply choices, answering, and red error styling.
- Run `make test-unit-app` and `(cd ui/packages/app && bun run typecheck)`. Report exactly what ran and what remains unverified.

Return findings in descending severity with file and line, exact fleet name and route, evidence path, reproduction steps, expected and actual result, and the smallest useful correction and regression test. Finish with a ship or hold recommendation. If no defects reproduce, say so and identify the remaining gaps. Do not infer full coverage from a successful inventory or a clean unit suite.
