**Changed**: `greet` takes `--shout`, which upper-cases the greeting.

**Tests**: `greet_prints_the_name`, `greet_shouts_with_the_flag` and `greet_without_a_name_is_a_usage_error` in `tests/greet.rs`.

## Defend this

- **Why an enum**: `Voice::Shout` says at the call what a `true` would not.
- **How to undo it**: revert the commit. It writes nothing that stays behind.
