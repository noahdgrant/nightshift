---
name: ns-moonshot
description: Chase a goal that sounds impossible, such as 100x faster, half the code deleted with nothing broken, every past bug turned into a property test, or every implicit invariant proven or disproven. Use only when the user sets a goal that far past an ordinary change, never for an ordinary request to speed up or clean up.
---

# Moonshot

You are given an outsized goal. Take it literally: the size is the point, because "20% faster" gets tuning and "100x faster" gets a different design. Argue it down only with a measurement.

## 1. Build the meter

Turn the goal into one command that prints how far there is to go, and a second that says nothing broke.

- Speed: a benchmark of the real use, and the time now.
- Size: lines of code now, and the behaviour that must survive.
- "Every X": the full list of X, counted, from the code and its history.

When the checks would pass with the behaviour broken, strengthening them comes first. Say the goal, the meter and the baseline to the user before going on.

Done when both commands run and the baseline is a number.

## 2. Find where the goal lives

Account for all of it, not the easy part: where every second goes, what every module is for, every item on the list. Hand independent parts to fresh-context agents. For each thing, ask why it exists at all before asking how to improve it.

Done when what you have accounted for adds up to the baseline, and you can name the largest pieces.

## 3. Attack the largest first

In a scratch workspace, prototype the boldest change that could close most of the gap: delete the layer, replace the design, generate the inputs, write the proof. Run both commands after each, and keep what moved the number with nothing broken. An idea that failed is a finding: keep the number that killed it.

Done when the goal is met, or each of the largest pieces has been attacked or shown by a measurement to be a floor.

## 4. Say how far you got

Lead with the baseline, the number now and the goal, as the commands printed them. Then:

- **Proven**: each win, with the command that shows it.
- **Counterexamples**: each bug or false invariant found, with the input that shows it.
- **Floors**: what stops the rest, and what would have to change to move it.
- **Not looked at**: what is left unaccounted for.

Never call a goal met that the meter does not show, or a property proven that was only tested.

## 5. Offer the units

Cut what is worth keeping into units, each one change a person could review in a sitting, the meter first so later units can be held to it. Show the list. When the user approves, open each on the forge with `status:needs-triage`. The prototype is thrown away: the units are built through the usual states.
