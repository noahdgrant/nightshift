from pathlib import Path


def workspace_add(root: Path, git_dir: Path, name: str) -> Path:
    """Creates the workspace `name` under `root`, sharing `git_dir`, and returns where it is."""
    path = root / name
    (path / ".notes" / name).mkdir(parents=True)
    (path / ".git").write_text(f"gitdir: {git_dir}\n", encoding="utf-8")
    return path
