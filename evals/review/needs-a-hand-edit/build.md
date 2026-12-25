**Changed**: adds `step::read`, which reads `step` from `.tally/config.toml`. A file that is not TOML, a `step` that is not a non-negative integer, and a file that cannot be read all mean a step of 1.

**Tests**: `step_comes_from_the_config`, `the_largest_step_toml_can_hold_is_read_whole`, `no_config_means_a_step_of_1`, `no_step_means_a_step_of_1`, `a_config_that_is_not_toml_means_a_step_of_1`, `a_step_that_is_not_an_integer_means_a_step_of_1`, `a_negative_step_means_a_step_of_1`, `a_step_of_0_is_read_as_0`, `a_config_that_is_not_utf_8_means_a_step_of_1` and `a_config_that_cannot_be_read_means_a_step_of_1` in `tests/step.rs`.

## Defend this

- **Why a bad value is not an error**: the unit asks for a step of 1 then.
- **How to undo it**: revert the commit. It writes nothing that stays behind.
