# mill

`mill` takes a unit of work, an issue, to a merged change with coding agents. Each unit has a workspace of its own, a linked git worktree.

`mill build <unit>` builds one unit. `src/forge.sh` reads its issue, and `tests/` holds a test of each command.
