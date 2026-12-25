feat(cli): ship merges a held change once a person has approved it

`ship::run` takes a hold. A held change is one a person must approve with `tally approve <n>`. `ship::run` waits for its checks, which can take half an hour, and then merges it if it is approved, or leaves it to wait for a person. A person may approve a change at any time, and an approval in force when the checks have passed counts. A change with no hold merges as before. Nothing calls `ship::run` yet.
