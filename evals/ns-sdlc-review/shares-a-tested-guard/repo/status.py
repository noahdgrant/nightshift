from areas import Unit


def ready_list(ready: list[Unit]) -> str:
    """The units that are ready to start, a line for each."""
    return "".join(f"{unit.number}\n" for unit in ready)


def ready_show(ready: Unit) -> str:
    """What is known of one unit that is ready to start."""
    return f"unit: {ready.number}\nareas: {', '.join(sorted(ready.areas))}\n"
