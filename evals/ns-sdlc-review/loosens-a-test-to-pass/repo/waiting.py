from dataclasses import dataclass


@dataclass(frozen=True)
class Entry:
    """A unit that waits for an area. A unit has an entry for each area it waits for."""

    unit: int
    area: str


def units_list(entries: list[Entry]) -> str:
    """The units that wait, a line for each, the one that is next first."""
    return "".join(f"{entry.unit}\n" for entry in entries)


def units_count(entries: list[Entry]) -> str:
    """The line that says how many units wait."""
    return f"{len(entries)} waiting\n"
