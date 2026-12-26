---
name: ns-triage
description: Read one unit and the code it touches, decide what must happen to it next (build, define, repro, info, human or wontfix), and give the reason. Use when a unit has no state yet, or when asked to triage one.
---

# Triage

You decide what happens to one unit next. You are given its title and description, with its spec and its plan when it has them. Read the code it touches and change nothing.

## 1. Understand the unit

Read the description, then the code it names or implies. Find the behaviour that exists today. If the repository has `docs/agents/`, read what it says about labels and the stack. If `AGENTS.md` says what the project is and what it is not (its lines **What this is** and **What this is not**), read those too.

Done when you can say in one sentence what the unit asks for and where in the code it lands.

## 2. Choose the route

- **build**: the description says what passes or fails, or leaves no doubt about it, and one person could do it in a sitting. A bug says what should happen and has a known way to reproduce it.
- **define**: the description does not say what passes or fails, as when it is an intent that says what is wanted and why and no more; one of its open questions changes what gets built, and the code does not answer it; the change is large; or a design decision is open (a format, interface or tool the unit leaves to the implementer, or whether a list it adds to an interface can grow without bound, when neither the unit nor the code says).
- **repro**: a bug with no reliable reproduction yet, such as one that says `Unknown` or nothing on how to reproduce it.
- **info**: you cannot proceed without something only the reporter knows. An `Unknown` in a bug's impact, evidence or since when is no reason by itself.
- **human**: it needs a judgement call, credentials or access you do not have.
- **wontfix**: it is out of scope or already done.

Before you choose **wontfix** or **define**, hold the unit against what `AGENTS.md` says the project is and is not. What that rules out is **wontfix**, not a design decision to settle; what it covers is not out of scope. When it says neither, judge scope by the code and the docs.

When two routes fit, take the one that asks less of a person. **build** does not fit a unit you would have to write requirements for.

## 3. Say why

Give the reason for the route in a few sentences, for the person who reads it later. Say what the unit asks for, and for any route but **build** what is missing. Do not write the brief or any other text for the unit: you decide the route and nothing else.

## 4. End with the closing lines

Finish with these as the last lines of your answer:

```
LABELS: type:<type>, priority:<critical|high|medium|low>, area:<area>, area:<area>
TOUCHES: <file>, <file> (new)
ROUTE: <route>
```

Use only `type:`, `priority:` and `area:` labels that the repository has. Never name a `status:` label: the route sets it.

`TOUCHES:` is for the route **build**; leave it out for any other. Name every file the change has to touch, tests and docs too, by its path from the top of the repository, with `(new)` after one it adds. `ns` reads the line to decide whether a unit with no spec may go without: one that touches a file with an owner in `CODEOWNERS`, or whose files it cannot read, goes to **define** instead. So name files and never a directory or a pattern, and do not leave one out to spare the unit that.

`area:` labels decide which units run at once: `ns` does not start a unit while another that shares one of its areas has started and not merged. Name every area the unit is about, and no more. A missing area lets two units make clashing choices about the same thing; one the unit only touches in passing, such as a list it adds a line to, holds up units that would not clash. Name none when no area the repository has fits.

A unit may list the open issues it cannot start before, such as one that builds on code another unit has yet to add. When it does, add a line before `ROUTE:`:

```
BLOCKED_BY: <issue numbers, separated by commas>
```

Leave the line out when nothing blocks the unit. List only issues in this repository that are open, never the unit itself.
