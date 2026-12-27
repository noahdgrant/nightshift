# Coding standards

A pattern a tool can catch is a check, not a rule here. The rest needs judgement.

The first sections hold in any language; the rest are for Rust and nightshift. How a change request is titled, what it closes and how many commits it has is in `AGENTS.md`.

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
- A test needs no other test. That it never waits on the clock has a section below.

## Errors, input and secrets

- Empty, zero and boundary values are handled.
- Every error is handled or passed on, never swallowed.
- A change of state happens whole or not at all. A second run, or a run after a crash, is safe.
- Untrusted input is validated where it enters, and never reaches a shell, a query, a path or a template unescaped.
- No secret or personal data goes into code, logs, fixtures, issues or change requests.

## Design has skills of its own

The rules for an API, a command line, a network service, a CI pipeline, permissions, documentation and the structure of code are in the skills `ns-design-api`, `ns-design-cli`, `ns-design-service`, `ns-design-ci`, `ns-design-permission`, `ns-design-documentation` and `ns-design-architecture`. A change of that kind is held to them.

## No issue numbers in committed files

A committed file never names an issue or change request by number. The number means nothing to a reader who can't see the tracker, and it goes stale when the work moves forge. Say what the issue was about.

Bad:

```
// Workaround for #730.
```

Good:

```
// A phase can leave read-only directories, which make the workspace unremovable.
```

## Single source of truth

Keep each meaning in a single place and point to it instead of restating it. A copy can drift from the original, and then the two disagree with no way to tell which is right.

Bad: the list of states in the code and again in the glossary.

Good: the glossary says where the list is.

## Retry what can pass, where it is safe

A call to a service outside the program fails for reasons that pass on their own, such as a dropped connection, a 5xx or a rate limit. Repeat such a call a few times, waiting longer each time, and report each failure. Do it in the one place that makes the call, so every caller gets it, and make the wait settable so a test can set it to zero.

Repeat only a call that is safe to make twice, and only a failure known to be transient. A permanent error (a 404, no permission, a missing program) fails at once, and so does an error nobody has classified: repeating it hides it and costs time. A call that is not safe to repeat, such as one that creates something, is made once; the step that made it runs again and looks before it acts.

Here that place is the seam that makes the call, with `retry::retry`, and the wait is a field.

Bad: a loop around every call that retries whatever went wrong.

Good: a list of the failures that can pass, a retry in the seam, and one test per kind of failure.

## Method names are noun_verb

A method on a trait is named for the thing it acts on, then the action. Methods that act on one thing sort together, and the name says what the thing is before what happens to it.

Bad:

```rust
fn add_workspace(&self, ...) -> Result<()>;
fn merge(&self, ...) -> Result<()>;
```

Good:

```rust
fn workspace_create(&self, ...) -> Result<()>;
fn change_request_merge(&self, ...) -> Result<()>;
```

The noun is a word from `GLOSSARY.md`.

## A tool's name stays in its own module

A seam (`vcs`, `forge`, `harness`, `os`) is a trait with one file per tool. The tool's name, its commands and its words appear only in that file. The trait and everything that uses it speak the glossary's words.

Bad: a command that builds a `Git` and passes it on, or a method called `pull_request`.

Good: `vcs::current()` is the one place that picks a tool, and the method is `change_request_get`.

## The best documentation is code

Code cannot lie; docs can. A name, a type, a test or `--help` says it first. Write down only what they cannot, such as why a choice was made, a constraint from outside, or how the parts connect. Delete a doc that says again what the code or another page says, correct or delete one that a change makes false, and add one when its reader needs it and nothing else can say it.

Bad: a page that lists each command's flags, which `--help` prints.

Good: no page.

Every path, command or file a committed file names exists in a fresh checkout, or is made by a step the file says to run.

## Take the well-trodden path

Prefer the conventional tool, library and pattern: the repo's existing choice first, then the ecosystem's standard. Agents do best on ground they have seen most, and they copy what sits nearby. A novel choice needs a stated reason, and once made it becomes the path to follow.

Bad: a hand-rolled argument parser next to commands that use `clap`.

Good: `clap`, like the other commands.

## A test never waits on the clock

A test never sleeps, and never asserts on real elapsed time. It waits for an event: a child exiting, a file appearing, a message on a channel. A real timeout in a test is only a hang guard: generous, and never the thing the test checks.

Bad: the test passes only if the child exits within a second.

```rust
let start = Instant::now();
kill(&child);
std::thread::sleep(Duration::from_millis(100));
assert!(start.elapsed() < Duration::from_secs(1));
```

Good: wait for the exit itself, with a hang guard the test never checks.

```rust
kill(&child);
let status = child.wait()?; // the test binary's own timeout is the hang guard
assert!(!status.success());
```

## A skill's change is shown to help

A change to the behaviour of a skill that has cases under `evals/` brings a case that fails on the old text and passes on the new, and no older case gets worse. `ns eval run <skill> --against <commit>` counts both. Read it case by case: an average hides the case that moved. What decides a case is its right runs: for a review case that names its defect, the runs that caught it, and for a conversation, the runs whose text had every point right. When its false findings rise, read them, for that count decides nothing there. Compare only counts of the same cases and the same scoring: a change to a case's files, or to how `ns` scores it, makes its earlier results say nothing about the new ones. `--against` runs both texts on the cases as they are now, so use that and never a report kept from before. Counts one run apart are `unclear`, not a change: repeat that case with `--case` and more `--runs`, and if it is still one run apart, take it as the same. The exit code says only that no case is `worse` or `unclear`, so look for the case that is `better` yourself. A change of wording alone brings no case, but still makes no case worse.

Bad: "the review skill is clearer now", with no run.

Good: a new case that names its defect and goes from 0 of 3 right to 3 of 3, and every other case `same` or `better`.

## The default is no comment

A licence header, a comment a tool reads and the contract of a public API stay. Any other comment earns its place by saying what no name, type or test can carry: a constraint from outside, or a reason without which a reader would undo the code. Delete a comment that restates the line below it, the file name, or the test's data.

Bad:

```rust
// Remove the temp dir.
fs::remove_dir_all(&tmp)?;
```

Good:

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
