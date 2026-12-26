**Changed**: added the `greet` command. `clap` requires the name and exits 2 with its usage line when it is missing.

## Testing

`greet_prints_the_name` and `greet_without_a_name_is_a_usage_error` in `tests/greet.rs` pass. Nothing else was run.

## Risk

None: the command is new and no other changes.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why no check of the name in `greet::run`**: `clap` already refuses a missing one, and the greeting prints any other as it is.
