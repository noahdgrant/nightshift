# mill

`mill` takes a unit of work, an issue, to a merged change with coding agents. Each unit has a workspace of its own, a linked git worktree. `mill night` works through the ready units while nobody watches.

The settings are in `mill.toml`. A value `mill` cannot use is an error that names the key and the file, and nothing runs.

| Key | Default | What it says |
| --- | --- | --- |
| `run.max_attempts` | 3 | How often a failed state is tried |
| `run.transcript_days` | 7 | How long transcripts are kept |
