# Coding standards

What a check cannot catch. A pattern a tool can catch becomes a check, not a rule here.

## A change does what was asked

Keep the diff to what the request names. Say what else you find instead of fixing it, and fix what your change breaks. Prefer deleting or reusing to a new abstraction, layer or option, follow the way the repository already does the job, and remove the old path a new one replaces. A new dependency or pattern states its reason.

Fix the cause, not the symptom. Prevent a mistake that can recur with a type first, a check next, and a sentence in a document last.

When the request leaves something open, or it, the code and the docs disagree, take the reading that changes least and say what you assumed.

## A commit says why

The title says what changed and the body says why.

## What a caller sees is a contract

Whatever a caller can observe, such as output, fields, flags, errors and file formats, is something a caller depends on. Add rather than change. A break is asked for and said, never a side effect.

## A change is proven by running it

Use the change the way a user would, with the real command, request or page, and look at the result. For a bug, repeat what was reported. Passing tests alone do not show it.

## Tests show behaviour

- Every behaviour and every branch a change adds has a test. A bug fix starts with one that fails without it.
- A test proves something no other test does, at the cheapest level that can.
- A test goes through the public interface and asserts literal expected values, so a refactor that changes no behaviour does not break it.
- A test needs no other test.
- A test never sleeps, and never asserts on real elapsed time. It waits for an event: a child exiting, a file appearing, a message on a channel. A real timeout is only a guard against a hang: generous, and never the thing the test checks.

## Errors, input and secrets

- Empty, zero and boundary values are handled.
- Every error is handled or passed on, never swallowed.
- A change of state happens whole or not at all. A second run, or a run after a crash, is safe.
- Untrusted input is validated where it enters, and never reaches a shell, a query, a path or a template unescaped.
- No secret or personal data goes into code, logs, fixtures, issues or change requests.

## Design has skills of its own

A change to an API, a command line, a network service, a CI pipeline, a release mechanism, permissions, documentation, a skill or a prompt, or the structure of code is held to the skill for it: `ns-design-api`, `ns-design-cli`, `ns-design-service`, `ns-design-ci`, `ns-design-release`, `ns-design-permission`, `ns-design-documentation`, `ns-design-eval` or `ns-design-architecture`.

## No issue numbers in committed files

A committed file never names an issue or change request by number, which means nothing to a reader who cannot see the tracker. Say what the issue was about.

## Single source of truth

Keep each meaning in a single place and point to it instead of restating it. When a copy drifts, nothing tells which of the two is right.

## Retry what can pass, where it is safe

A call to a service outside the program can fail for a reason that passes, such as a dropped connection, a 5xx or a rate limit. Repeat it a few times with `retry::retry`, waiting longer each time, and report each failure. Do it in the seam that makes the call, so every caller gets it, and keep the wait in a field, so a test can set it to zero.

Repeat only a call that is safe to make twice, and only a failure known to be transient, with a test for each kind. A permanent error (a 404, no permission, a missing program) fails at once, and so does an error nobody has classified, for repeating it hides it. A call that is not safe to repeat, such as one that creates something, is made once; the step that made it runs again and looks before it acts.

## Method names are noun_verb

A method on a trait is named for the thing it acts on, a word from `GLOSSARY.md`, then the action: `workspace_create` and `change_request_merge`, not `add_workspace` and `merge`.

## A tool's name stays in its own module

A seam (`vcs`, `forge`, `harness`, `os`) is a trait with one file per tool. The tool's name, its commands and its words appear only in that file, and one function, such as `vcs::current()`, picks the tool. The trait and everything that uses it speak the glossary's words: `change_request_get`, never `pull_request`.

## The best documentation is code

Code cannot lie; docs can. A name, a type, a test or `--help` says it first. Write down only what they cannot, such as why a choice was made, a constraint from outside, or how the parts connect. Delete a doc that says again what the code or another page says, correct or delete one that a change makes false, and add one when its reader needs it and nothing else can say it.

Every path, command or file a committed file names exists in a fresh checkout, or is made by a step the file says to run.

## Take the well-trodden path

Prefer the conventional tool, library and pattern: the repository's existing choice first, then the ecosystem's standard. Agents do best on ground they have seen most, and they copy what sits nearby. A novel choice needs a stated reason, and once made it becomes the path to follow.

## A skill's change is shown to help

A change to the behaviour of a skill that has cases under `evals/` brings a case that fails on the old text and passes on the new, and no older case gets worse. A change of wording alone brings no case, but still makes no case worse.

`ns eval run <skill> --against <commit>` runs both texts on the cases as they are now. Use that, never a report kept from before: a change to a case, or to how `ns` scores it, makes older results say nothing.

- Read it case by case, for an average hides the case that moved, and look for the `better` one yourself: the exit code says only that no case is `worse` or `unclear`.
- The right runs decide a case. When a point of its `counts` moves, such as the number of findings, read the outputs, for that count decides nothing.
- `no difference shown` is not that there is none. When the counts differ, repeat that case with `--case` and more `--runs`.

## The default is no comment

A licence header, a comment a tool reads and the contract of a public API stay. Any other comment earns its place by saying what no name, type or test can carry: a constraint from outside, or a reason without which a reader would undo the code. Delete a comment that restates the line below it, the file name, or the test's data. This one stays:

```rust
// The phase may still hold files open here on Windows; removal waits for the child to exit.
fs::remove_dir_all(&tmp)?;
```

## Name what a value means

A type says what its value means. Use a named struct, not a tuple whose fields can be swapped. Use an enum, not an `Option` whose `None` means something ("run everything") nor a `bool` flag argument. Match every enum case by name, not with `_`.

Bad: `None` means "run every step", and a test can't tell unset from empty.

```rust
fn steps(files: Option<Vec<PathBuf>>) -> Vec<Step>
```

Good:

```rust
enum Scope { All, Files(Vec<PathBuf>) }
fn steps(scope: Scope) -> Vec<Step>
```
