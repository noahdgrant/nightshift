feat: a repository sets how long ship waits for CI

## Problem

How long `mill ship` waits for the checks is a flag, `--ci-timeout-seconds`. The CI of one of our repositories is slow, so I have to pass the flag on every run, and when I forget it a slow run fails the unit.

## Proposed outcome

A repository says it once, in `mill.toml`.
