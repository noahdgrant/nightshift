# Coding standards

These hold in any language, and a session follows them whether or not `ns` started it. `ns init` wrote this first version once. The file is the repository's own: change it, and add what its language and tools need. A pattern a tool can catch is a check, not a rule here.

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
- A test needs no other test and never waits on the clock: fake the time, or wait for the event itself.

## Errors, input and secrets

- Empty, zero and boundary values are handled.
- Every error is handled or passed on, never swallowed.
- A change of state happens whole or not at all. A second run, or a run after a crash, is safe.
- Untrusted input is validated where it enters, and never reaches a shell, a query, a path or a template unescaped.
- No secret or personal data goes into code, logs, fixtures, issues or change requests.

## Comments and docs are true

A comment says why, not what. A change updates the docs it makes stale. Every path, command or file a committed file names exists in a fresh checkout, or is made by a step the file says to run.

## Design has skills of its own

The rules for an API, a command line, a network service, a CI pipeline, permissions and the structure of code are in the skills `ns-api-design`, `ns-cli-design`, `ns-service-design`, `ns-ci-design`, `ns-permission-design` and `ns-architecture-design`. A change of that kind is held to them.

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

Bad: a loop around every call that retries whatever went wrong.

Good: a list of the failures that can pass, a retry in the place that makes the call, and one test per kind of failure.
