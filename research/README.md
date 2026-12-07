# Research

Sources kept for reference when designing nightshift: talks, posts and screenshots, saved so a later session can read them without finding them again. One folder per topic. Each folder's entry below says where a source came from and what we took from it.

A transcript is fetched with the `youtube-transcript` skill (`.claude/skills/youtube-transcript/`). A screenshot gets a line here that restates its text, because a session cannot search an image. A web page is kept as a link and a summary in our own words, with the date it was read, and not as a copy.

## self-improvement

Saved 2026-11-08 and 2026-11-09. Four sources on how to trust and improve what coding harnesses produce. The first three led to the workarounds and "Defend this" sections of the build summary, the fix level of a review finding, the retrospective state with its rubrics and grades, `ns grades` and `ns improve`. The fourth is the source of the units that measure models and cost.

- `holmes-warp-self-improvement-transcript.md`: Ben Holmes (Warp), ["Your AI Agent Is Hiding Its Mistakes From You"](https://youtu.be/pz74r-4dGfQ), AI Engineer. Sessions are graded against markdown rubrics by a judge session. The failing grades go to a daily improvement session that proposes changes to skills and configuration. Scores over time show whether a merged change helped. A session that works around a wrong instruction without saying so is the main thing the grading finds.
- `mitchellh-whiteboard-defense.png`: a post by Mitchell Hashimoto (@mitchellh), 2026-09-16, the "whiteboard defense". Whoever ships customer-facing work must be able to explain it and defend its decisions when asked: why X and not Y, what a malicious actor does, which data structure and why, where it fails. Line-level knowledge of the code is not required. Proofs of concept and demos are exempt.
- `poteto-architecture-improvement-layers.png`: a post by lauren (@poteto), 2026-10-16, "whenever you correct your agent". Fix the cause at the highest layer that removes the whole category: the codebase (types, boundaries), then static analysis (lint rules, tests, CI), then prose (comments, rules, `AGENTS.md`, skills), and last human review, the layer that scales worst. The post is cut off at the bottom of the screenshot.
- `lloyd-warp-factory-that-improves-itself-transcript.md`: Zach Lloyd (Warp), ["How to Build a Software Factory That Improves Itself"](https://youtu.be/nKjPBAw_N_0), AI Engineer, read 2026-11-09. The same loop as the Holmes talk, with the case for measuring on your own data. The factory is defined in a versioned repository (workflows, skills, tool servers, benchmarks, where sessions run), so a session can change it. Every run is scored by a judge, and the failures are grouped by pattern, with a count of how often each was seen, into proposed changes to the factory. Past real runs are replayed on other models to chart quality against cost, and the chart drives which model does which work. He also tracks cycle time and the cost of each change, and the share of spend that goes to scoring. For checking work he advises checking it against a spec and having a session produce evidence from a user's side. The factory can pick the past runs worth keeping as benchmark cases. He argues sessions should run sandboxed, since a local session holds the powers of whoever is logged in. The model names in the transcript are speech-to-text and may be wrong.

## service-design

Saved 2026-11-09. For the code nightshift builds when the repository is a network service.

- `awasthi-system-design-in-12-lines.jpg`: a post by Saumya Awasthi (@iamsaumyaawasthi), "System Design in 12 lines". Each line pairs a symptom with a pattern: slow reads, a cache; write spikes, a queue; too much traffic, a load balancer; a read-heavy database, read replicas; a write-heavy database, sharding; slow queries, indexes; slow file loads, object storage and a CDN; temporary failures, retry with backoff; too many requests, rate limiting; one service failing, a circuit breaker; duplicate requests, idempotency keys; can't see what broke, logs, metrics and tracing. Seven of the twelve are scale levers to add when the symptom is measured. The other five (retry, rate limiting, circuit breaker, idempotency, observability) belong in every service.
- [Safety Nets and Guardrails](https://friendgineers.rosenshein.org/posts/2025/04/07/), Leon Rosenshein, 2025-04-07, read 2026-11-09. A guardrail acts before a mistake, so the mistake is hard to make: types that admit only valid values, builders that fail at once, an API that is hard to misuse. A safety net acts after one, so the damage is limited: top-level error handling, transactions that roll back, recovery. They are separate and a system needs both. Guardrails are the same idea as the top layers of the improvement layers above.

## code-review

Saved 2026-11-09.

- [Solving code review at Anthropic](https://claude.dev/blog/solving-code-review-at-anthropic/), Addy Osmani, Morgan Westlee Lunt and Qing Wang, published 2026-10-15, read 2026-11-09. The Claude Code team writes about 90% of its code with Claude and moved most review to machines and earlier in the work, keeping people for risky decisions. The steps it describes: verify before the change request exists, with a fresh-context reviewer; an automated review of every change by several bug-hunting sessions, with a separate group of verifier sessions voting on each finding and style-only findings dropped; a blocking security pass; blocking CI; human approval tiered by risk, where sensitive paths always need a person, an automated approval never counts as a person's, and an approval covers one commit; a merge queue that retests on the newest main; feature flags and a staged release with a one-step rollback. To make review settle, it caps the rounds, re-reviews only the diff after the first rounds, flags the whole class of a bug and not one instance, and reports no repeated findings. Every incident or revert becomes a test case for the reviewer, which is scored on that set daily, so a change to its prompts is kept only if the score holds. Noise is measured by how authors answer comments. The numbers it reports, taken from a summary of the page and not checked against the page itself: changes landing in the monorepo rose from about 2,500 a day to over 30,000, the revert share fell by over 40%, a change passing after one round of review and fixes rose from 65% to 78%, and one needing five or more rounds fell from 8.9% to 1.5%.

## api-first

Saved 2026-12-07. Led to the "Driven by an API" rules of `ns-architecture-design`.

- `hashimoto-standup-rex-transcript.md`: Mitchell Hashimoto on [The Standup #80](https://www.youtube.com/watch?v=PEuGhjZnScI), speech-to-text. At about 37:36: every UI element and interaction has to be defined by an API, so that agents and a person's own programs can drive it; today a GUI is made programmable by hooking its accessibility features, which is bolted on. A button cannot ship without an API, nor a table view without its data source being queryable. Their own channel's [CLI demo](https://www.youtube.com/watch?v=9fcfDF8SBnc) says the same of the multiplexer: anything the graphical client does, the command line can do.

## moonshot

Saved 2026-12-07. Led to the `ns-moonshot` skill.

- `poteto-delusional-prompts.jpg`: a post by lauren (@poteto), 2026-11-28: "your prompts should feel a little delusional". The examples: make this 100x faster; delete half the codebase without breaking anything; turn every bug we've ever fixed into a property test; find all implicit invariants, formally prove them or find counterexamples.
