---
name: ns-api-design
description: "How an interface that other code calls is shaped so it is hard to misuse and can change without breaking its callers: the contract first, one error shape, validation at the edge, addition over change, safe retries. Use when a unit adds or changes an HTTP, RPC or GraphQL endpoint, a library's public function or type, or a payload or schema that other code reads."
metadata:
  upstream:
    - addyosmani/agent-skills@63128d0d4515:skills/api-and-interface-design
---

# API design

Reference only. Everything a caller can observe becomes something a caller depends on (Hyrum's law): field order, error text and timing, not only what the docs promise. Expose what you mean to keep. A command line is `ns-cli-design`'s.

## Contract first

- **Write the contract before the code behind it**: the types or schema of each input, output and error, committed with the change.
- **Types admit only valid values.** A kind of thing with variants is one tagged type, not a struct of optional fields. Each kind of id is its own type, so one cannot be passed as another.
- **Input and output are separate types.** A caller cannot send what the server sets, such as an id or a creation time.

## One way, everywhere

- **The interface's existing conventions come first**: names, casing, ids, times, paging and errors. A new interface takes the ecosystem's.
- **One error shape**: a code a program can match, a message a person can read, and details when they help. No endpoint signals failure another way, and no internal detail leaks into one.
- **In HTTP**, a path names a thing and the method is the verb, `PATCH` changes only the fields sent, and the status says whose fault it was: `4xx` the caller's, `5xx` the server's. Never `200` with an error in the body.
- **A list that can grow without bound is paged from its first release**, with a stable order, because paging added later breaks every caller. When neither the unit nor the code says whether it can grow, page it.

## Validate at the edge

Check what comes from outside where it enters: a request, a form, a setting, and a response from another service, which is untrusted however reliable the service is. Past the edge, code trusts the types and checks nothing again.

## Change by addition

- **Add, do not change.** A new input field is optional, with a default that keeps the old behaviour. A field is never renamed, removed, retyped or given a new meaning.
- **One version.** Extend the interface; a second version beside it is two to maintain and a choice forced on every caller.
- **When a break is what the unit asks for**, it carries the breaking-change label, the old form works for one release, and every caller in the repository moves in the same change.

## Safe to retry

A write a caller may send twice takes an idempotency key, or its docs say it must not be retried.

- **The key names the intent, not the attempt.** It comes from the caller or the event that started the work and is the same on every retry. A new random value or a timestamp per attempt guards nothing.
- **Claim it in one atomic write** that a unique constraint backs. Reading and then inserting is a race.
- **The same key with a different payload is an error**, never the first response again.
- **A second call while the first runs** gets a chosen answer: a conflict, a bounded wait, or an accepted-and-pending status. It never runs the work.
- **A timeout means unknown, not failed.** Write down the intent before the effect, so a crash leaves something to settle.
- **Keys are kept longer than the longest path that can send the call again**, such as a replayed dead-letter queue.

## Proof

Tests call the interface as a caller does and assert literal values: each success, each error's code and status, input refused at the edge, and for a keyed write a replay, a changed payload and two calls at once.
