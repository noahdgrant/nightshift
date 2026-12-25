You plan the unit below. You are given its title and its description, which holds the spec, or an intent that already says what passes or fails.

## The format of your reply

Answer with only the section below, starting at the `## Slices` line, and nothing before or after it:

```
## Slices

1. **<title>**: <the behaviour this slice adds>. Proof: <how a test or the real surface shows it>.
2. ...
```

When a policy names this stage, the section ends with the line that starts **Policies**, after an empty line.

The one exception is an intent that says nothing that can pass or fail: answer without a `## Slices` line, in a sentence that says what is missing. `ns` then leaves the unit as it was.
