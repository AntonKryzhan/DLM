#!/usr/bin/env python3
"""Historical reviews admit exact revisions, not unrelated source changes."""
import json
from pathlib import Path
import tempfile
import unittest
import check_dln_compatibility as compatibility

ROOT = Path(__file__).resolve().parents[1]


class ReviewedSourceTests(unittest.TestCase):
    def test_all_historical_snapshots_report_the_exact_reviewed_windows_fix(self):
        for snapshot in sorted((ROOT / 'docs').glob('DLN_BASELINE_*.json')):
            result = compatibility.check(ROOT, snapshot)
            self.assertEqual(result['status'], 'passed', result['failures'])
            protected = json.loads(snapshot.read_text())['protected_files']
            reviewed_paths = set().union(*(updates for updates, _ in compatibility.REVIEWED_UPDATE_GROUPS))
            expected = set(protected) & reviewed_paths
            self.assertEqual({entry['path'] for entry in result['reviewed_source_updates']}, expected)

    def test_every_review_rejects_unknown_digests_paths_and_baselines(self):
        for updates, reason in compatibility.REVIEWED_UPDATE_GROUPS:
            for relative, update in updates.items():
                baselines, new = update[:2]
                if isinstance(baselines, str):
                    baselines = (baselines,)
                for old in baselines:
                    with self.subTest(path=relative, baseline=old, revision=new):
                        self.assertEqual(compatibility.reviewed_source_update(relative, old, new), {
                            'path': relative, 'baseline_sha256': old, 'current_sha256': new,
                            'reason': reason if reason is not None else update[2],
                        })
                        self.assertIsNone(compatibility.reviewed_source_update(relative, old, '0' * 64))
                        self.assertIsNone(compatibility.reviewed_source_update(relative, '0' * 64, new))
                        self.assertIsNone(compatibility.reviewed_source_update('other.c', old, new))

    def test_checkout_matches_latest_review_and_rejects_actual_mutations(self):
        latest = {}
        for updates, _ in compatibility.REVIEWED_UPDATE_GROUPS:
            latest.update(updates)
        for relative, update in latest.items():
            baselines, new = update[:2]
            if isinstance(baselines, str):
                baselines = (baselines,)
            for old in baselines:
                with self.subTest(path=relative, baseline=old):
                    self.check_reviewed_source(relative, old, new)

    def check_reviewed_source(self, reviewed_path, old, new):
        original = (ROOT / reviewed_path).read_bytes()
        self.assertEqual(compatibility.digest(original), new)
        mutation = bytearray(original)
        mutation[len(mutation) // 2] ^= 1
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            network = root / 'network.c'
            network.write_text('int dlm_net_stable(void) { return 1; }\n')
            snapshot = root / 'baseline.json'
            for relative, expected, content, status in [
                (reviewed_path, old, original, 'passed'),
                (reviewed_path, old, original + b'\n/* unreviewed */\n', 'failed'),
                (reviewed_path, old, bytes(mutation), 'failed'),
                (reviewed_path, '0' * 64, original, 'failed'),
                ('other.c', old, original, 'failed'),
            ]:
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_bytes(content)
                snapshot.write_text(json.dumps({'format': 'DLM-DLN-COMPAT-v1', 'baseline_version': '0.134.0',
                                               'protected_files': {relative: expected}, 'network_c_source': 'network.c',
                                               'network_c_abi': compatibility.c_functions(network.read_text())}))
                result = compatibility.check(root, snapshot)
                self.assertEqual(result['status'], status, (relative, expected, result))


if __name__ == '__main__':
    unittest.main(verbosity=2)
