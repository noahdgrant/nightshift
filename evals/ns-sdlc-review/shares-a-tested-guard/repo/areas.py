from dataclasses import dataclass


@dataclass(frozen=True)
class Unit:
    """A unit of work, and the areas of the code it changes."""

    number: int
    areas: frozenset[str]
