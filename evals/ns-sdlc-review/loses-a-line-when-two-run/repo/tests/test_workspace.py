import tempfile
import unittest
from pathlib import Path

from workspace import workspace_add


class WorkspaceAdd(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name, "workspaces")
        self.git_dir = Path(tmp.name, "repo", ".git")
        self.git_dir.mkdir(parents=True)

    def test_a_workspace_shares_the_git_directory(self):
        path = workspace_add(self.root, self.git_dir, "seven")
        self.assertEqual(path, self.root / "seven")
        self.assertEqual((path / ".git").read_text(), f"gitdir: {self.git_dir}\n")
        self.assertTrue((path / ".notes" / "seven").is_dir())
