---
name: ns-design-documentation
description: "What a README, a docs page or a code comment is for, and when to write none: the code says it first, and text is replaced or deleted before any is added. Use when a unit adds or changes a README, a docs page or a code comment. Not for a design doc, a spec or a plan."
---

# Documentation design

Reference only. The best documentation is code: a name, a type, a test, `--help`. The second best is only what code cannot say: why a choice was made, a constraint from outside, how the parts connect.

## Before you write

- **Name the reader and the one job** they open the page to do. What does not help with that job is not on the page.
- **Write nothing** when the code, a test, `--help` or an error message says it, or can be made to.
- **Replace or delete first.** Correct or delete what the change makes false. Add what that reader needs and nothing else can tell them, such as how to use a feature that `--help` cannot explain.
- **One home for each fact.** Elsewhere, link to it.
- **What you know because you built it does not belong**: the internals, the rare cases, how it was before.

## A README

It is for someone who does not use the project yet: what it does and for whom, how to install it, the first real use, and where the rest is. Not each command, flag or setting.

## Comments

The default is no comment. Before you write one, a reason included, let a name, a type or a test carry it. Delete one that restates or narrates the code, tells its history, or holds old code.

## What stays

- A licence header, and a comment a tool reads.
- The contract of a public API: a doc comment that says what a public item does, returns or fails with.
- A constraint from outside the code, with its source, such as a standard or a fault in a dependency.
- A reason that no name, type or test can carry, and without which a reader would undo the code.
