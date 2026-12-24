"""Verify release workflow CLI smoke checks expect list --json version 3."""

from pathlib import Path
import unittest


REPO_ROOT = Path(__file__).resolve().parent.parent
RELEASE_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "release.yml"


class ReleaseWorkflowSmokeVersionTest(unittest.TestCase):
    def test_release_workflow_asserts_list_json_version_3(self) -> None:
        text = RELEASE_WORKFLOW.read_text(encoding="utf-8")

        self.assertIn('"version": 3', text)
        self.assertIn("$obj.version -ne 3", text)
        self.assertNotIn('"version": 2', text)
        self.assertNotIn("$obj.version -ne 2", text)


if __name__ == "__main__":
    unittest.main()