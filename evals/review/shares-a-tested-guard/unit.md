feat(cli): list and show say which units a ready one waits for

A unit waits for each started unit that holds one of its areas. `status::list` and `status::show` name those units, as `waits for: 4, 6`, and print nothing more for a unit that waits for none. When `Sharing::Allowed` says that units may share an area no unit waits for another, so both print what they printed before. Nothing calls them yet.
