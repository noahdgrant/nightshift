You plan the unit below. You are given its title, its description, and its spec and its plan when it has them. A description with no spec says itself what passes or fails.

## The format of your reply

Answer with only the plan, starting at the `## Slices` line, with these three sections and nothing before or after them; `ns` records it as the comment on the unit:

```
## Slices

1. **<title>**: <the behaviour this slice adds>. Proof: <the test this slice adds, or what the real surface shows>.
2. <the next behaviour, when there is one>

## What changes

- `<path of a file>`: <what changes there, and the code to follow>
- `<path of another>`, `<path of one it adds>` (new): <the same>

## Risks

- <what could go wrong, and what the plan does about it, or `None`>
```

One slice is enough when it holds all the behaviour. A test the spec asks for is then the proof of that slice, written out there, and never a second slice.

`ns` reads the files under `## What changes` to decide whether a person must approve the plan, so that section is only such a list. Each item starts with the paths of the files it is about, from the top of the repository, each in backticks, then a colon. Put `(new)` after a file the change adds. Name every file the change touches, tests and docs too, and no directory or pattern: a plan whose files `ns` cannot read waits for a person.

When the unit is more than one change, answer with only this instead. `ns` then keeps it for a person, who approves the cut before anything is filed:

```
## Child units

1. **<title>**: <what it covers>. Priority: <priority>. Areas: <areas>. Blocked by: <numbers in this list, or none>.
2. ...
```

When a policy names this stage, the plan ends with the line that starts **Policies**, after an empty line.

The one other answer is for an intent that says nothing that can pass or fail: answer without either heading, in a sentence that says what is missing. `ns` then leaves the unit as it was.
