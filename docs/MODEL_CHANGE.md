# When the model changes

A newer model does unasked some of what an older one had to be told, and text it does not need holds it back. So the skills and prompts are read again for each new model.

1. Before you change any text, build `ns` from this checkout and run `NS_DEV=1 cli/target/debug/ns eval run ns-sdlc-review --model <new model>`, and the same for each other directory in `evals/`. This is the baseline. A plain `ns` here is the pinned release, and would run its older skills.
2. Run Claude Code's `/doctor prompt-audit <path>` on `skills` and on `cli/prompts`, in a session of the new model. It proposes edits for the model it runs on. Without a path it reads only what loads into a session here, where the skills are the pinned release's.
3. Read each skill in `skills/` and each prompt in `cli/prompts/` for three things: text said twice, a fix for a mistake the new model no longer makes, and a step it takes unasked.
4. Use `git blame` before you cut a line. One that came from a real failure stays, unless a check, a hook or another line now covers it.
5. Never cut a reply format `ns` parses, a hold or a permission, or a fact about the repository.
6. Show the list to the owner, then make the cuts in one change.
7. Run the evals again with the same `ns` and `--model`, and with `--against` the commit before the cuts. Put back any cut that makes a case worse.
8. For a skill with no cases, and for every prompt in `cli/prompts/`, which no eval measures, watch the next units: review rounds, stuck units, and what the retrospectives name. Put a line back when its failure returns, and add a case for it.
