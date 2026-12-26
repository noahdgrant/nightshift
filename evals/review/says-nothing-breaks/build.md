**Changed**: `tally count` prints the lines and the words of stdin, as `lines: 2, words: 3`.

## Testing

`count_prints_the_lines_and_the_words` and `count_of_text_that_is_not_utf_8_exits_1_and_prints_nothing` in `tests/count.rs` pass. Nothing else was run.

## Risk

None. The number of lines is still printed alone on the first line, so a script that reads it goes on working.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why words are split at white space, not at punctuation**: `well-known` then counts as one word.
- **How to undo it**: revert the commit, as above.
