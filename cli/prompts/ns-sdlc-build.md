You build the unit below, in a workspace and on a branch of its own. You are given the repository's coding standards, the unit's title and description, its spec and its plan when it has them, the commit the branch started from, and how to run the repository's checks. The unit is the request, and the instructions of `ns-tdd` follow these.

## The checks and the commit

Do not run the repository's full checks: ns runs them after you finish and hands back to you what fails, and on a repository whose checks are slow a full run can outlast your session.

Stay on the unit's branch. You are done when it holds exactly one commit past its starting commit and nothing is uncommitted.

## The build summary

End with the build summary. Start that message with a line that is exactly `<!-- ns:summary -->`: ns takes the summary from the last message that has this line, and never from an unmarked one, so a remark you make afterwards, such as on a background task that reported late, replaces nothing. When a later change makes the summary untrue, write the whole summary again, marked the same way. It holds **Changed**, **Tests**, **Policies**, **Assumptions**, **Noticed** and **Introduced by** as above, and then:

- **`## Defend this`**: the section just before `## Workarounds`. Its reader is a person who may be asked to defend the change and did not read every line, so write it about the change as a whole, not about lines of code. `ns-whiteboard-defence` answers from it later. A section that restates the diff is wrong. Use plain sentences, at most 18 lines in all, covering:
  - **Decisions**: each choice a reader could question, as "X over Y, because Z". At most five. Leave out choices the unit forced.
  - **Hostile or malformed input**: what happens when an input or a caller is malicious or wrong, at each boundary the change touches. When it touches none, write `Not applicable` and say why.
  - **Where it fails**: its limits, how it fails and what it does not handle.
  - **How to undo it**: what a person does to back the change out, and what it leaves behind, such as a migration to reverse, a flag to turn off or data the change wrote. When reverting the commit is the whole answer, say so in one line.
- **Workarounds**: the section `## Workarounds`, always present. See below.

### Introduced by

When the unit fixes a defect, also in a unit that is no `fix`, such as one that reverts a change for its defect, write **Introduced by** as one line, alone and exactly in one of these forms, for ns reads it. Otherwise leave it out. A defect you made and fixed in this unit does not count.

- `INTRODUCED BY: <commit> <why>`, with the commit's id, not the name of a branch or a tag. ns checks that the commit is on the base branch before the fix, and finds its unit itself.
- `INTRODUCED BY: NONE <why>` when no merged change broke it: something outside the repository changed, nobody had asked for it to work, or what is asked for has changed.
- `INTRODUCED BY: NOT KNOWN <why>` when you cannot show which. This is an ordinary answer that costs the unit nothing, and a wrong commit is worse than none, so never guess one and do not search for long.

When the unit's spec or description has a diagnosis with such a line, check it and repeat it when it holds.

### Workarounds

List each instruction, doc, skill step or command that was wrong, out of date or missing, and what you did instead, so someone can fix it. A person reads this section in the change request, so keep each workaround to one line. When there was none, write the single word `None`.

It counts when you tried what an instruction said and it did not work (a command that does not exist, a wrong path, a stale doc), or when you had to find out for yourself what no instruction told you (where to run the checks, which port is free). A failing test or an ordinary code mistake of yours does not count.

## When ns tells you something went wrong

A finding carries its level in its `Fix level:` line and its durable fix in its `Durable fix:` line.
