# The evals of this repository

`ns eval run --help` says how an eval is written, what a run can reach and how to read the report. This page says only what holds for the cases here. `NS_DEV=1 cli/target/debug/ns eval run <skill>` runs them with the `ns` of this checkout.

No eval measures what `ns` tells the session of a unit, in `cli/prompts/`: only the skills, as an ordinary session gets them.

- The cases of `ns-sdlc-intent`, `ns-sdlc-spec` and `ns-sdlc-plan` are talks: each has `answers`, an empty one where the user knows no more.
- Cut a case down from a unit that is done, and change the names.
- For a plan, give each Must of the spec a point.
- A point on something only an answer tells needs phrases that any plain question about it would have. A test in `cli/src/commands/eval/case.rs` asks for each such answer in a few ways, so add yours there. Leave out a phrase that a reply has when it only repeats the request, and do not start an answer with yes or no, for it may meet another question.
- What the session is to see for itself, such as that a large piece of work has to be cut up, is in no answer.
- A case for a policy has the page in `repo/docs/policies/`.
- `ns-sdlc-review` gets `REVIEW.md` and the coding standards of this repository through `from-project`, so a change to either is measured with `--against`. `ns` proposes cases for it itself: a change that passed its review and that a later unit found a defect in.
