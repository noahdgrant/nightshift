fix(cli): a unit that waits for two areas is listed and counted once

A unit that waits for two areas is shown twice: `tally queue` prints its number on two lines, and `tally status` counts it as two units. Each must take it as one unit, however many areas it waits for. The commands print what `queue::list` and `queue::count` return.
