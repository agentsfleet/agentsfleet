---
name: orly-spec
description: |
  Turn an idea into a reviewed spec under docs/v{P}/pending/: brainstorm, review
  and resolve with the Elephant-Goldfish Model (EGM), draft from the spec
  standard, and land it through a docs-only Pull Request. Use on "spec this",
  "create a spec", "new milestone", "spec out X", or any TODO.md attempt.
---

# orly-spec

A spec is the rulebook the building agent ships from. This skill owns the steps
and writes no code. The rules a spec must meet live in `.orly/standards/spec.md`,
and its shape in `.orly/standards/spec-template.md`.

## Steps

1. **Check the setup.** Run `orly doctor` and stop on any red line.
   When `.orly/orly.json` enables `workflow.memory`, load Notion `Core Rules`, `Projects`, and latest `Sessions` (`MEM-BOOT`) before exploring.
2. **Explore.** Restate the idea in your own words. Find prior art in this
   repository and its siblings under `~/Projects`, then run EGM's
   `egm-brainstorm` on the idea.
3. **Choose.** Emit a 5-part Decision Packet (Trigger, Grounded facts, Premise
   check, 2–3 Options with ASCII picture + `my call`, Updates & capture) through
   AskUserQuestion when available. A timed-out question is not an answer: wait.
   Record the owner's verbatim words with `orly note "<QUOTE>" --spec <PATH>`
   once the spec file exists (and log an ADR in Notion `Decisions`).
4. **Name.** Fetch `origin/main`, then pick the next free `M{N}_{WS}` across
   `git ls-tree -r --name-only origin/main docs/` and
   `git log origin/main --name-only --pretty=format: -- 'docs/v*/'` (plus Notion
   under `workflow.memory`). Write `docs/v{P}/pending/M{N}_{WS}_P{priority}_{CATEGORIES}_{NAME}.md`.
5. **Draft.** Copy the spec template, fill it in standard order, and delete every `tpl:` hint. Every Dimension names its test, and every failure mode its negative test. If the goal cannot be a test name or a `[?]` survives, stop and keep the spec in `pending/`.
6. **Review.** Run the EGM review yourself, because its `egm-review` and
   `egm-resolve` skills refuse model invocation. The EGM root is the
   `installPath` that `~/.claude/plugins/installed_plugins.json` records for
   `egm@egm`, or in Codex the folder under `$CODEX_HOME/plugins/cache/egm/egm/`.
   On runtimes without a local EGM cache, check the configured EGM path or review
   against `.orly/standards/spec.md` with fresh subagents.

   The feature range ends before `## Sections`, and the detailed range starts
   there. Run the stages in order, and a stage's reviewers in parallel:

   | Stage | Reviewers | Range | Standard |
   |---|---|---|---|
   | 5 | `egm:egm-zoom-out` | whole spec | `zoom-out-standard.md` |
   | 6 | `egm:egm-comprehension` | both ranges | `re-implementation-standard.md` |
   | 7 | `egm:egm-design`, `egm:egm-structural`, `egm:egm-style` | feature | `feature-spec-standard.md` |
   | 8 | `egm:egm-zoom-out`, given stage 5's findings | whole spec | `zoom-out-standard.md` |
   | 9 | `egm:egm-implementation-readiness`, `egm:egm-codebase-details`, `egm:egm-style` | detailed | `implementation-readiness-standard.md` |

   Each reviewer is a fresh subagent with no conversation. Its prompt holds
   `Mode: REVIEW`, the spec's absolute path and range, and two standards. They
   are the stage's file under `<EGM root>/resources/document_standards/` and
   `.orly/standards/spec.md`.

   The prompt asks for each finding's severity (Blocker, Major or Nit), lines
   and reason. Without the `egm:` agent types, start a general-purpose subagent
   that first reads the file in `<EGM root>/agents/` whose frontmatter `name`
   is the type. With no subagent tool, stop.

   Write no review file, in the repository or out of it; the findings stay in
   the session. Resolve them as `egm-resolve` does: PROPOSE FIX with the exact
   edit, or CONTEST with the code or rule that answers it.

   Apply accepted fixes to the spec after stages 7 and 9, before the next
   stage, and rerun a stage at most once. Scope and design calls go to the
   owner, and `orly note` records each ruling.

   Discovery records the model, its version, the finding counts, and each
   contested finding with the reason it was declined. Pipe the structured review
   JSON into `orly review --spec <PATH>` and run `orly gate spec <PATH>` until green.
7. **Land.** Cut `docs/m{N}-<slug>-spec` from the fetched `origin/main`,
   commit the spec, push, and open a docs-only Pull Request. The default
   branch requires pull requests.
