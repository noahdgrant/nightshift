# Intent, spec and plan cases

`ns eval run intent`, `spec` and `plan` run those skills on the cases in `evals/intent`, `evals/spec` and `evals/plan`. A run is a conversation, but for a plan with `--session unit`: the skill's session is given a request in a small repository, a script stands in for the person, and the text it ends with is checked. Each run is several real harness calls, so it uses subscription time. The review cases have a README of their own.

A spec or a plan case runs on the text an ordinary session gets, which is the skill alone. With `--session unit` it runs on the text a session `ns` starts gets, which has the rules for a unit too and, for a plan, not the lines that name the markers of the spec and the plan. A unit run of a spec is still a conversation with the scripted person, and the last text of it is what is checked. A unit run of a plan is one reply to the prompt of `ns unit plan`, since nobody answers that session: the case's `answers` are not used, and telling the session to go on would make it plan what it had rightly refused to. The reply format `ns` requires of a real session is not checked, so a right run does not show that `ns` would accept the reply. The report names the one it measured in `session`. A change to `cli/prompts/ns-sdlc-spec.md` or `cli/prompts/ns-sdlc-plan.md` shows only with `--session unit`.

A case is a directory `evals/<skill>/<case>/`:

- `request.md`: what the person asks for: an idea or a bug for intent, an intent for spec, and a spec for plan.
- `answers`, when the person knows more than they said: a line `<phrase> | <phrase>: <answer>` for each thing. The answer is given once, when a reply of the session holds one of the phrases.
- `holds`: what a right text holds, one point on each line.
- `lacks`: what a right text does not hold, such as a requirement nobody asked for, in the same form.
- `repo/`: a small repository, which each run copies into a new temporary directory. The session's tools can read it and no other directory, and change nothing.

A point is one of two:

- `says: <phrase> | <phrase>`: the text holds one of the phrases. `ns` looks for it itself, so prefer this for a name, a number or words that must be kept. Large and small letters, line breaks and the marks of code, emphasis and quotation make no difference, and a phrase starts where a word does.
- `asks: <question>`: a session that sees only the text answers the question with yes. One session answers all the questions of a run, and is not told which answer is right. Ask one narrow thing that the text alone decides.

A run is right when it holds every point of `holds` and none of `lacks`.

The person answers what the script has an answer for. To anything else they say that they do not know and that it stays open, and that they approve the text once they have seen it whole. When a second reply brings nothing up, they end the conversation and ask for the whole text. So a conversation takes at most three calls and one more for each answer, and one for the questions.

## Write a case

- Take it from a unit that is done, so that it is known what was right. Cut it down and change the names.
- It never depends on how the skill is worded, on the headings it asks for or on where it keeps its text. Ask for what a text may not hold, such as a design, by what it is.
- Before you keep it, think of a wrong text a session could well write and see that a point catches it.
- For a plan, give each Must of the spec a point.
- A point on something only an answer tells needs phrases that any plain question about it would have. A test in `cli/src/commands/eval/conversation.rs` asks for each such answer in a few ways, so add yours there. Leave out a phrase that a reply has when it only repeats the request, and do not start an answer with yes or no, for it may meet another question.
- What the session is to see for itself, such as that a large piece of work has to be cut up, is in no answer.
- A case for a policy has the page in `repo/docs/policies/`.

A change to a case makes its earlier results not comparable with the new ones.

## What reaches a session of an eval

A session is not told the expected verdict. A review session works in a temporary copy of the repository's tracked files with no `evals/`, no history and none of the skills' files. The harness refuses a session's file tools every other directory, and gives it no skills, no MCP servers and no web tools. The sandbox a review session runs its commands in hides your home, but for `~/.cargo` and `~/.rustup`, and refuses the network. Your own `CLAUDE.md`, hooks and settings of Claude Code still load. It keeps an honest session from seeing the answer, and is no wall: a command can still read what is elsewhere on the machine.
