"""Tests of private_guard.py in throwaway repositories: python3 -I tools/test_private_guard.py"""
import os
import subprocess
import tempfile
import unittest

TOOL = os.path.join(os.path.dirname(os.path.abspath(__file__)), "private_guard.py")
HOOKS = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), ".githooks")
SECRET = "Zorblax 77"


class Guard(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = os.path.join(self.tmp.name, "r")
        remote = os.path.join(self.tmp.name, "remote.git")
        subprocess.run(["git", "init", "-q", "--bare", remote], check=True)
        subprocess.run(["git", "init", "-q", "-b", "main", self.repo], check=True)
        for k, v in (("user.name", "t"), ("user.email", "t@example.invalid"), ("core.hooksPath", HOOKS), ("commit.gpgsign", "false")):
            self.git("config", k, v)
        self.git("remote", "add", "origin", remote)
        self.names(SECRET + "\n")

    def tearDown(self):
        self.tmp.cleanup()

    def names(self, text):
        self.write(".private-names", text)
        self.write(".git/info/exclude", ".private-names\n")

    def write(self, name, text):
        with open(os.path.join(self.repo, name), "w") as f:
            f.write(text)

    def git(self, *a):
        return subprocess.run(["git", *a], cwd=self.repo, capture_output=True, text=True)

    def commit(self, name, text, *flags, msg="m"):
        self.write(name, text)
        self.git("add", "-f", name)
        return self.git("commit", "-m", msg, *flags)

    def test_clean_work_passes(self):
        self.assertEqual(self.commit("a.txt", "fine\n").returncode, 0)
        self.assertEqual(self.git("push", "origin", "main").returncode, 0)

    def test_content_message_file_name_path_and_sample_are_refused(self):
        self.assertNotEqual(self.commit("a.txt", "x\nsee %s here\n" % SECRET).returncode, 0)
        self.assertNotEqual(self.commit("a.txt", "fine\n", msg="fix " + SECRET.lower()).returncode, 0)
        self.git("reset", "-q")
        self.assertNotEqual(self.commit(SECRET + ".txt", "fine\n").returncode, 0)
        self.git("reset", "-q")
        self.assertNotEqual(self.commit("b.txt", "/ho" + "me/someone/x\n").returncode, 0)
        self.git("reset", "-q")
        self.assertNotEqual(self.commit("part.CATPart", "x").returncode, 0)

    def test_part_of_a_longer_word_passes(self):
        self.assertEqual(self.commit("a.txt", SECRET + "8 and x" + SECRET + "\n").returncode, 0)

    def test_report_does_not_spread_the_name(self):
        r = self.commit("a.txt", SECRET + "\n")
        self.assertIn("a.txt:1", r.stderr)
        self.assertNotIn(SECRET, r.stderr)

    def test_push_refuses_a_name_that_a_later_commit_removed(self):
        self.commit("a.txt", SECRET + "\n", "--no-verify")
        self.commit("a.txt", "fine\n", "--no-verify")
        self.assertNotEqual(self.git("push", "origin", "main").returncode, 0)

    def test_push_refuses_a_name_added_inside_a_merge(self):
        self.commit("a.txt", "one\n")
        self.git("checkout", "-q", "-b", "side")
        self.commit("b.txt", "two\n")
        self.git("checkout", "-q", "main")
        self.commit("c.txt", "three\n")
        self.git("merge", "-q", "--no-commit", "side")
        self.write("a.txt", SECRET + "\n")
        self.git("add", "a.txt")
        self.git("commit", "-q", "-m", "merge", "--no-verify")
        self.assertNotEqual(self.git("push", "origin", "main").returncode, 0)

    def test_removing_a_name_is_allowed(self):
        self.commit("a.txt", SECRET + "\n", "--no-verify")
        self.assertEqual(self.commit("a.txt", "fine\n").returncode, 0)

    def test_missing_list_refuses(self):
        os.remove(os.path.join(self.repo, ".private-names"))
        self.assertNotEqual(self.commit("a.txt", "fine\n").returncode, 0)


if __name__ == "__main__":
    unittest.main()
