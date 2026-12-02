# SPDX-License-Identifier: GPL-3.0-only
import pathlib
import tempfile
import unittest

from stage_v07_texture import SOURCE_PATHS, git, resolve, stage

class StageControls(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = pathlib.Path(self.temp.name)
        self.repo = self.root / "repo"
        self.repo.mkdir()
        git(self.repo, "init", "-q")
        git(self.repo, "config", "user.email", "fixture@example.invalid")
        git(self.repo, "config", "user.name", "Fixture")
        for path in SOURCE_PATHS:
            p = self.repo / path
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text("before\nkeep1\nkeep2\nkeep3\nkeep4\nkeep5\nkeep6\nkeep7\nlast\n")
        (self.repo / "unrelated.txt").write_text("baseline\n")
        git(self.repo, "add", ".")
        git(self.repo, "commit", "-qm", "base")
        self.base = resolve(self.repo, "HEAD")
        for path in SOURCE_PATHS:
            p = self.repo / path
            p.write_text(p.read_text().replace("before\n", "texture fix\n"))
        (self.repo / "unrelated.txt").write_text("must not transplant\n")
        git(self.repo, "commit", "-qam", "texture source")
        self.source = resolve(self.repo, "HEAD")
        git(self.repo, "checkout", "--detach", self.base)

    def local(self, conflict=False):
        p = self.repo / SOURCE_PATHS[0]
        if conflict:
            p.write_text(p.read_text().replace("before\n", "local conflicting ABI\n"))
        else:
            p.write_text(p.read_text().replace("last\n", "local preserved ABI\n"))
        (self.repo / "unrelated.txt").write_text("local preserved file\n")
        git(self.repo, "commit", "-qam", "local checkpoint")
        return resolve(self.repo, "HEAD")

    def test_isolation_and_scope(self):
        local = self.local()
        result = stage(self.repo, self.root / "out", local, self.source, self.base)
        self.assertEqual(result["status"], "staged_for_review")
        self.assertEqual(result["staged"], sorted(SOURCE_PATHS))
        self.assertTrue(result["source_head_unchanged"])
        self.assertTrue(result["source_status_unchanged"])
        worktree = pathlib.Path(result["worktree"])
        self.assertEqual((worktree / "unrelated.txt").read_text(), "local preserved file\n")
        self.assertIn("local preserved ABI", (worktree / SOURCE_PATHS[0]).read_text())
        self.assertIn("texture fix", (worktree / SOURCE_PATHS[0]).read_text())
        self.assertNotIn("texture fix", (self.repo / SOURCE_PATHS[0]).read_text())
        self.assertEqual(resolve(self.repo, "HEAD"), local)
        self.assertEqual(git(self.repo, "status", "--porcelain").stdout, b"")

    def test_conflict_retains_original(self):
        local = self.local(conflict=True)
        result = stage(self.repo, self.root / "out", local, self.source, self.base)
        self.assertEqual(result["status"], "conflict_or_apply_failure")
        self.assertIn(SOURCE_PATHS[0], result["unmerged"])
        self.assertTrue(result["source_head_unchanged"])
        self.assertTrue(result["source_status_unchanged"])
        self.assertIn("local conflicting ABI", (self.repo / SOURCE_PATHS[0]).read_text())
        self.assertEqual(git(self.repo, "status", "--porcelain").stdout, b"")

    def test_dirty_and_wrong_checkpoint_reject(self):
        local = self.local()
        with self.assertRaises(ValueError):
            stage(self.repo, self.root / "wrong", self.base, self.source, self.base)
        (self.repo / SOURCE_PATHS[0]).write_text("uncommitted local work\n")
        with self.assertRaises(ValueError):
            stage(self.repo, self.root / "dirty", local, self.source, self.base)
        self.assertFalse((self.root / "wrong").exists())
        self.assertFalse((self.root / "dirty").exists())

    def test_output_inside_repo_reject(self):
        local = self.local()
        with self.assertRaises(ValueError):
            stage(self.repo, self.repo / "out", local, self.source, self.base)
        self.assertFalse((self.repo / "out").exists())

if __name__ == "__main__":
    unittest.main()
