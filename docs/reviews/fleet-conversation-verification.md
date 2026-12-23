# Fleet conversation verification

**Restore and verify** keeps the sample chat states in its transcript. **Play sample run** shows admission, work, streaming, and completion through the composer and Summary.

[HTML prototype](../human_app.html#linkwarden-restore)

**CLI sign-in** includes both approval screens in the same prototype. Its browser flow explains the return to the terminal. The device flow shows a single unbroken device code.

[CLI sign-in prototype](../human_app.html#cli-device-approval)

## Problems and fixes

| Problem | Fix and evidence |
|---|---|
| A generic waiting message hid whether the daemon had started. | Use the existing admitted and received events, then the recorded plan step or tool target. Recovered running history and fresh tool evidence also advance a queued reply. |
| Guffy disappeared on completion and selection pulses could interrupt focus. | Share one sprite sheet with the existing loader artwork. The 24px resting sprite remains mounted, and the selected fleet stays current after its pulse. Reduced motion keeps the selection and suppresses the pulse. |
| Reconnect could advertise stale work or erase the visible partial reply after Stop. | Pause the activity display through a transport gap, including the daemon's catch-up event. Resume it with new turn evidence. Keep the already displayed partial text when the saved cancelled turn has no answer. |
| Rapid text chunks and long histories caused layout work. | Animate one appended suffix per paragraph and retain settled row identity. Keep ordinary reply changes out of Summary's saved work input. Read each plan once per reply content and avoid copying or parsing settled replies for each chunk. |
| A failure needed a useful next step. | Lead with the reported cause and show which operation failed or was interrupted. Offer the approved retry when the original request can be resent, and open the recorded details on demand. Link Summary to the failed turn. Align the Page receipt's header, link, and output gutter. |
| Summary could lose the result after reload or present a waiting reply as complete. | Read the saved processed answer or completed plan to show Result. Use the verified approval inbox to show attention or Result. Use the pending count while the inbox read is unverified. |
| The CLI approval page split the device code and described access generically. | Show the exact requested scopes with descriptions. Align the approval card and result states. Keep the loopback address in the normal OAuth submission and use plain language on the visible page. |
| A live Sources assertion counted the preview as the full list. | Check the five-row preview, open the complete list, and assert every source before and after reload. |
| Vercel runs the website prebuild on Bun 1.4.4, which fails with jsdom 31.1.0 through 31.3.0. | Pin website jsdom to 31.0.1, the newest release that passed on Vercel's Bun version. The design system uses jsdom 31.3.0. |

## Keeping the browser views aligned

Browser checks open the approved HTML alongside routed React components. They compare sender alignment, cue colors and timing, sidebar selection, tool receipt layout, and Guffy’s resting pixels.

Both themes run at desktop and phone widths. The checks compare the sender row during admission, work, and completion. They also check the Thinking baseline, failure card typography and spacing, keyboard focus, and whether the retry action is reachable.

The Guffy comparison reads the two rendered sprites in memory. The suite keeps no PNG baselines in Git. Playwright saves diagnostic screenshots on failure.

The Merge watch Summary also checks the saved Result and the full section order in both surfaces.

[Browser comparisons](../../ui/packages/app/tests/e2e/fleet-conversation-motion.spec.ts)

The CLI checks compare the same approval scopes and card geometry in both themes. They also cover keyboard order, result focus, and the phone layout at 320px. Route tests assert the submitted OAuth parameters and Allow and Deny actions.

[CLI approval checks](../../ui/packages/app/tests/e2e/oauth-facade.spec.ts) · [Route checks](../../ui/packages/app/tests/oauth-facade-routes.test.tsx)

For an approved design change, update the prototype and compare the affected state with React. Add a direct assertion for the changed property or interaction. Review the two views side by side for differences outside those checks.

The prototype synchronization test checks that the HTML embeds the same named scenarios, fixtures, and checkpoints used by the browser tests.

## Fleet and tool coverage

Nine named fleets contain 120 inline cases. They cover 29 conversations, 57 tools, ten saved restore receipts, four privacy cases, four prime setups, and sixteen human checkpoints. **Run a release tool audit** covers the tool and privacy examples in one release check.

[Case inventory](../../tests/fixtures/fleets/hitl/scenarios.json) · [Tool audit](../human_app.html#tool-audit)

| Scope | Evidence |
|---|---|
| Fleet navigation and tabs | Browser tests open each named case through its fleet. They check the title, selection, transcript, and brief. The tab sweep checks the prototype in both themes at desktop and phone widths. |
| Tool inventory | A test compares the registered renderer names and the runner's advertised tools with the saved cases. It checks success, failure, interruption, running, and unknown outcomes for each visible tool. |
| Receipts | Tests expand all 71 tool, restore, and privacy cases in the release audit. Routed React checks compare visual disclosure and verify the expected outcomes or privacy rules. |
| Live effects | Four prime fixtures feed the deployed browser and CLI checks. External deliveries and approval decisions require their own observed evidence from the agreed workspace. |

The broad local matrix passed 373 browser cases. A 288-case rerun covered the named fleets, browser approval, and conversation behavior. The final 70-case sweep included both failure examples, device and browser approval, and the prototype tabs in both themes on desktop and phone.

[Scenario tests](../../ui/packages/app/tests/e2e/fleet-scenario-acceptance.spec.ts) · [HITL prompt](fleet-hitl-prompt.md)

A new registered tool fails the inventory check until it has a case. An external MCP server can advertise other tools at runtime. Record those offers and effects in the live ledger.

## TypeScript review

The independent review reproduced a stale queued state when the first frame after a gap was tool, process, subagent, or durable task activity. Those frames now advance the waiting row. Summary uses the saved reply to restore Result after reload.

[Queue and Stop checks](../../ui/packages/app/lib/streaming/fleet-stream-reply-frames.test.ts)

The adversarial review reproduced loss of a cancelled reply's partial text. The detail read now keeps that text when there is no saved answer. An expanded tool row also stops its loading cue during a gap.

The visual review found a different failure hierarchy in React. The mock and React now put the reported cause above the operation and recovery action.

The converter test checks 100 and 1,000 settled turns. In both cases thirteen appended updates reconvert thirteen active replies and zero settled entries. The registry still copies the ordered array when the active turn changes.

Tool groups use the shared reply projection to decide which group can show the run's duration.

[Conversion check](../../ui/packages/app/components/domain/conversation/thread/useFleetThreadEntries.test.tsx)

The dependency check used Bun 1.5.0 and found 64 dependency updates across the app, design system, and website. The website's jsdom compatibility pin is the exception to the stable dependency refresh.

A frozen install and the version check for 0.190.0 both passed.

## Conversation performance

The baseline is the merged Fleet UI at `eddfd13989`. The same Chromium workload started with 40 rows and added 380. It sampled 70 scroll frames per run, then sent at least 60 chunks.

[Repeatable workload](../../ui/packages/app/tests/e2e/fleet-conversation-performance.spec.ts)

Each viewport ran three times. Desktop was 1440 × 1000 and the phone viewport was 390 × 844. These timings measure component rendering with fixture traffic.

| Measurement (ms) | Desktop before | Desktop after | Mobile before | Mobile after |
|---|---:|---:|---:|---:|
| History insertion, median | 386.1 | 205.2 | 331.1 | 186.2 |
| Scroll frame interval, p95 | 16.8 | 16.7 | 16.8 | 16.8 |
| Longest scroll frame interval | 33.4 | 33.3 | 33.4 | 33.3 |
| First text in the DOM, median | 26.7 | 26.1 | 26.0 | 26.5 |
| Streaming frame interval, p95 | 16.8 | 16.8 | 16.8 | 16.8 |
| Gap between visible text updates, p95 | 18.1 | 26.2 | 24.9 | 18.8 |

History insertion improved by 47% on desktop and 44% on phone in this workload. Streaming frame cadence held steady. The p95 gap between visible text updates rose on desktop and fell on phone.

The timing test checks the mounted history and attaches raw arrival and frame samples. The refreshed production build measured 90.84 kB incremental gzipped for fleet detail against a 100.35 kB budget. The size check reads the emitted chunk lists with Next.js and applies the existing route budgets.

### Stability follow-up against `697af927c9`

Run started now uses the Thinking sweep immediately in Chat and Summary. Reduced motion and forced colors keep the label static.

The browser compares the sweep at 0 and 180 ms, aligns the three parts of the Thinking line, and checks its ellipsis on narrow screens. Expand Thinking to read the full text.

Compaction has a single status. Recovery pauses competing activity until fresh evidence arrives.

An interrupted provider reply keeps partial text, offers a retry for a replayable request, and keeps the diagnostic in Technical details. Summary takes the reader to the interruption without loading older history.

These changes affect presentation and recovery. Provider connectivity requires separate verification.

The same 420-row workload ran six times per revision and viewport in alternating batches. The table gives the median of each run metric during development, before final focus and preview refinements.

| Measurement (ms) | Desktop before | Desktop after | Phone before | Phone after |
|---|---:|---:|---:|---:|
| History insertion | 259.0 | 234.5 | 209.2 | 252.8 |
| Scroll frame interval, p95 | 16.8 | 16.8 | 16.8 | 16.8 |
| First text in the DOM | 33.4 | 31.1 | 31.9 | 35.8 |
| Streaming frame interval, p95 | 16.8 | 16.8 | 16.8 | 16.8 |
| Gap between visible text updates, p95 | 50.4 | 44.4 | 39.3 | 39.1 |

Scroll and streaming cadence held steady. Bulk insertion took 24.5 ms less on desktop and 43.6 ms more on phone. The mobile result needs further measurement on physical devices.

## Live dev checks before deployment

The API reported healthy database and queue connections on 0.180.0 with the same source tree as the #935 merge. The test workspace had an active runner and the configured default model answered.

The exact chat marker appeared once in saved history. The command receipt recorded `bun --version`, exit code 0, and output 1.5.0. The model’s reply matched that result.

The raw stream replayed chunks after reconnect and history contained one final reply. The dev Stop request returned 200 after the first answer chunk. A new turn in the same fleet answered after cancellation.

The shared browser connection failed. Those live checks establish CLI and API behavior on the dev baseline. The worktree's visual and partial-reply checks used the browser fixtures.

The deployment before these changes missed the full Sources list and the secret-approval card. Its CLI fleet-steering case also ended `sleeping`. The updated Sources test expands the list before checking it.

[Baseline deployment](https://github.com/agentsfleet/agentsfleet/actions/runs/50522836756)

After the merge, dev reported 0.190.0 and a ready API. A real `run_command` returned Bun 1.5.0 with exit code 0, and its reply appeared once in saved history.

On the first acceptance attempt, the research test hit a redirect to `www.iana.org/domains/reserved`. The approval card reported that request details were unavailable. Both checks passed on retry.

The retry reached the dashboard's page error after the API returned the settled scheduled wake.

CLI steering ended `sleeping` in both attempts.

[Deployed verification](https://github.com/agentsfleet/agentsfleet/actions/runs/50550773445)

## Saved replies and access changes in 0.325.0

A completion can arrive without a final answer or a preceding chunk. The browser then reads the saved reply over HTTP. If the stream reported revoked access before that read finished, the response could still change the cached conversation.

The stream now cancels pending turn detail requests and retry timers on revocation or teardown. The result handler checks the original signal and run attempt before applying a response. This also covers a fleet that reopens while the old request is still pending.

[Revocation and reopen test](../../ui/packages/app/lib/streaming/fleet-stream-registry.revoked.test.ts) · [Final reply recovery](../../ui/packages/app/lib/streaming/fleet-stream-detail-recovery.ts)

The client serializes sends for each fleet and keeps the operation ID when delivery is uncertain. It checks stream sequence and attempt IDs, then reads saved history after gaps. A successful reconnect alone cannot establish that the model resumed work.

The React store keeps settled rows stable, but replying still copies the turn array and groups the loaded history. Measure both insertion and streaming on the target device before drawing conclusions about longer conversations.
