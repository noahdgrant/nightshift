#!/bin/sh
# Runs CI locally: the fmt, clippy and test checks .github/workflows/ci.yml runs.
# CI runs this script through `ns check`, so it cannot call `ns check` itself.
# --fast skips the tests.
set -eu
# A hook inherits what git was run with, such as `git -c`, and the tests run git in repositories of
# their own. Git lists the variables that belong to one repository, all but the namespace.
# shellcheck disable=SC2046 # each name is a word
unset GIT_NAMESPACE $(git rev-parse --local-env-vars)
cd "$(dirname "$0")/../cli"
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
[ "${1-}" = --fast ] || cargo test --locked
