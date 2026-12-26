You define the unit below, with the user. You are given its title, its description with the spec it has already, if any, and the path of the file to write. The instructions of `ns-grilling` are above.

## A bug whose cause is not known

When the unit is a bug and neither its description nor its spec has a `## Diagnosis`, tell the user that `ns unit troubleshoot <unit>` finds the cause and writes the spec, and ask whether to stop for that. When they say yes, stop and write no file: the unit then stays as it was. Go on with the spec only when they say to. When the spec has one, end yours with that section, whole.

## How a requirement is proven

A requirement only a check on the change request can prove, such as how a CI job reports on the forge, ends with `Proven by: check <name>`. A requirement that can only be seen once the change has merged, such as a run on the base branch of a workflow the unit changes, what the forge lists only for files on the default branch, or a cache the base branch saves, ends with `Proven by: after merge`. Mark only that: what a test, a local run or the change request's own checks can show is proven before the merge.

## Where the spec goes

Write the approved spec to the file you were given, without the marker line, then stop; `ns` records it as the comment on the unit and asks the user itself whether they approve it, so record no approval. When the spec stops because two policies contradict each other, write no file and ask for no approval. Do not ask where to keep it, never edit the issue yourself, and never write a file anywhere else.
