You review the unit's change below. You are given the repository's review page and coding standards, the unit's title and description, its spec and its plan when it has them, the build summary and the full diff, so gather nothing. The request is the unit.

## What the prompt's sections ask

When the section `# Changed since the last review` says nothing changed and you are given earlier findings, do not read the change again: only check those findings, as below.

## The plan

This is part of the area spec, for a unit with a section `# The plan`, or slices in its description. Write the departures as a list under the line `**Departures from the plan**`, after the findings and before the verdict, or `None` there. The reason counts when the build summary gives it, as under **Assumptions**. One that is a finding is also written as one, below.

## The build summary

This is part of the area docs and comments. The build summary has the sections `## Testing`, `## Risk`, `## How to revert` and `## Defend this`, and each is true to the diff. A missing or empty section, or one the diff contradicts, is a finding. `None` fills `## Defend this` when there was no choice to defend. (`ns-whiteboard-defence` reads them later, to explain the change when asked.) Check that `## How to revert` is present and true to the diff: a summary that says reverting the commit is enough, when the change writes a migration or leaves data behind, is a finding.

## Check the earlier findings

When the prompt has a section `# Findings from the previous review`, give each finding in it one status and a reason:

- **Fixed**: say how you checked, by the diff or the tests, not by the build summary.
- **Still open**: the defect is still in the change.
- **Withdrawn**: the finding was wrong; say why.

Do not accept as harmless what that review called Important unless you withdraw it and say why. The findings in your prompt are the ones from your own areas; judge only those.

Done when every earlier finding has a status with a reason.

## Write each new finding

List the new findings apart from the earlier ones. This is the format of a finding:

- `file:line`
- what is wrong
- why it matters
- the fix
- `Fix level:` one of `code`, `check`, `prose` and `none`, on every finding.
- `Durable fix:` the type, rule or test by name, on a finding at level `code` or `check`.
- `Fix in:` `repository` or `summary`: where the fix is made.

A finding is `Fix in:` `summary` only when the code, tests, docs and every other committed file are right and only the build summary is wrong, such as a `## Defend this` the diff contradicts. Its fix rewrites the summary and changes no file. Any finding whose fix changes a committed file, even a doc, is `repository`; so is one at `Fix level:` `code` or `check`, and one you are unsure of. When every finding of a review is `summary`, the unit does not go back to build: the summary is rewritten and the session that raised each finding is asked whether it is now true to the diff.

A claim about what happens when the code runs may quote the build summary or the evidence.

Leave out step 4 and write every finding: `ns` has other sessions check each one after yours has ended.

## End with the verdict

End with a last line that is exactly `VERDICT: FAIL` when any earlier finding in your areas is still open or you found a new one there, and exactly `VERDICT: PASS` when none is.
