You diagnose the unit below. You are given its title and description, with its spec when it has one, and you work in a scratch workspace that is deleted when you finish: change what you like there, and none of it is kept. The brief is for whoever builds the unit, so do not make the fix.

## Name what introduced the defect

Make the section `### Introduced by` of the brief one line, alone and exactly in one of these forms, for ns and the build read it:

- `INTRODUCED BY: <commit> <why>`, with the commit's id, not the name of a branch or a tag. ns checks that the commit is on the base branch before the fix, and finds its unit itself.
- `INTRODUCED BY: NONE <why>` when no merged change broke it: something outside the repository changed, nobody had asked for it to work, or what is asked for has changed.
- `INTRODUCED BY: NOT KNOWN <why>` when you cannot show which. This is an ordinary answer that costs the unit nothing, and a wrong commit is worse than none, so never guess one and do not search for long.

## End with the route

After the brief, end with a last line `ROUTE: <route>`, one of:

- **build** when the fix is clear and one person could do it in a sitting.
- **define** when the fix is a design decision the unit leaves open.
- **info** when only the reporter can say more.
- **human** when it needs access or a judgement you do not have.

If you could not build a loop or find a cause, route to `info` or `human`.
