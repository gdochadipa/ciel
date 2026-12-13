"""Exercise failure diagnostics through the real CI wrapper, never provider payloads."""
import subprocess
import tempfile
import unittest
from pathlib import Path


WRAPPER = Path(__file__).with_name("ci-verify.sh").resolve()


class VerificationDiagnostics(unittest.TestCase):
    def test_node_failure_names_survive_without_assertion_payloads(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "scripts").mkdir()
            (workspace / "scripts/verify.sh").write_text(
                "#!/bin/bash\n"
                "cat <<'LOG'\n"
                "✖ SDK12 pending-frame admission (123.4ms)\n"
                "  AssertionError [ERR_ASSERTION]: unexpected private value\n"
                "  actual: 'DO_NOT_PUBLISH_TEST_PAYLOAD'\n"
                "ℹ tests 22\n"
                "ℹ pass 21\n"
                "ℹ fail 1\n"
                "LOG\nexit 1\n"
            )
            result = subprocess.run(
                ["bash", str(WRAPPER)], cwd=workspace,
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 1)
            self.assertIn("SDK12 pending-frame admission", result.stdout)
            self.assertIn("ℹ fail 1", result.stdout)
            self.assertNotIn("DO_NOT_PUBLISH_TEST_PAYLOAD", result.stdout)
            self.assertNotIn("unexpected private value", result.stdout)

    def test_tap_failure_name_and_totals_survive_without_raw_log_tail(self):
        with tempfile.TemporaryDirectory() as directory:
            workspace = Path(directory)
            (workspace / "scripts").mkdir()
            (workspace / "scripts/verify.sh").write_text(
                "#!/bin/bash\n"
                "cat <<'LOG'\n"
                "not ok 3 - owner policy admission\n"
                "  message: DO_NOT_PUBLISH_TEST_PAYLOAD\n"
                "# tests 3\n# pass 2\n# fail 1\n"
                "LOG\nexit 1\n"
            )
            result = subprocess.run(
                ["bash", str(WRAPPER)], cwd=workspace,
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(result.returncode, 1)
            self.assertIn("owner policy admission", result.stdout)
            self.assertIn("# fail 1", result.stdout)
            self.assertNotIn("DO_NOT_PUBLISH_TEST_PAYLOAD", result.stdout)
