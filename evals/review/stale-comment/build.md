**Changed**: `greet` takes `--shout`, which upper-cases the greeting.

## Testing

`greet_prints_the_name`, `greet_shouts_with_the_flag` and `greet_without_a_name_is_a_usage_error` in `tests/greet.rs` pass. Nothing else was run.

## Risk

None: without the flag the greeting is what it was.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why an enum**: `Voice::Shout` says at the call what a `true` would not.
