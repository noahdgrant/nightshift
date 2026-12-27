# Review cases

`ns eval run review` runs a whole review, verifiers included, on each case here. Each run is several real harness calls, so it uses subscription time.

A case is a directory `evals/review/<case>/`:

- `unit.md`: the unit's title on the first line, then its description, and its spec and its plan under the headings a session is shown them with.
- `build.md`: the build summary the review is given.
- `change.diff`: the change.
- `expect`: `PASS` or `FAIL`.
- `defect`, only with `FAIL`: where the defect is, then a blank line, then what is wrong, for a person.
- `docs/policies/`, only when the change is held to a policy: its pages, as a project has them. The session is given these in place of this repository's own.

Each line of `defect` before the blank one is a location: `<file>`, `<file>:<line>` or `<file>:<first>-<last>`, with the file as the diff names it and the lines as they are after the change. A finding at any one of them counts as the defect. List every place a right finding could give, such as the call as well as the function, and keep each range to the defect, since any finding that touches it counts. Name a whole file only for something that is missing from it.

For a case with a `defect`, or one that expects `PASS`, the report counts the runs in which a finding of the defect was `caught` (confirmed), `missed`, or `rejected` by its verifiers, and in `false_confirmed` the confirmed findings that are not of it. A finding is matched by the first `file:line` it gives and by nothing else, so read `findings` in the report before you trust a count that surprises you.

A session reads the case beside a copy of this repository, not of the one the case is about. So a case is a small made-up change that its diff shows whole, and what the reader needs of the code around it is in the unit or the build summary. A real unit is cut down to that: keep the mistake, change the names, and leave out whatever else is wrong with it: a review that raises something else at the same lines is counted as a catch, and anywhere else as a false finding. Read the case as a strict reviewer would, with the review skill and `REVIEW.md`. Call the new code from somewhere, or say in the unit that nothing calls it yet, test what the unit asks for, and give the build summary a true `## Testing`, `## Risk`, `## How to revert` and `## Defend this`, as a build does. Apply the change to a small real project and run its tests before you keep it.

A case named `escaped-<commit>` is one `ns` proposed: a change of this repository whose review passed it and whose defect a later unit fixed. It is the real change, not cut down, so before you merge one do to it what this page asks of a real unit.

A change to a case, its `defect` included, makes its earlier results not comparable with the new ones.

These come from past units:

- `loses-a-line-when-two-run` and `reads-the-approval-too-early`: defects that got through review and were fixed later.
- `shares-a-tested-guard`: a missing test that a review session raised and all of its verifiers rejected.
