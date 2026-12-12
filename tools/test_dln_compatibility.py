#!/usr/bin/env python3
"""The reviewed Windows fix must not admit any other protected-source change."""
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
            reviewed_paths = (set(compatibility.REVIEWED_SOURCE_UPDATES)
                              | set(compatibility.REVIEWED_NATIVE_S2_UPDATES)
                              | set(compatibility.REVIEWED_WINDOWS_SEH_UPDATES)
                              | set(compatibility.REVIEWED_MATH_UPDATES)
                              | set(compatibility.REVIEWED_CPU_VULKAN_UPDATES)
                              | set(compatibility.REVIEWED_QUIC_UPDATES)
                              | set(compatibility.REVIEWED_REALTIME_UPDATES))
            expected = set(protected) & reviewed_paths
            self.assertEqual({entry['path'] for entry in result['reviewed_source_updates']}, expected)

    def test_runtime_exception_rejects_mutations_other_paths_and_other_baselines(self):
        for relative, (old, new, _) in compatibility.REVIEWED_SOURCE_UPDATES.items():
            if (relative in compatibility.REVIEWED_CPU_VULKAN_UPDATES or relative in compatibility.REVIEWED_QUIC_UPDATES
                    or relative in compatibility.REVIEWED_REALTIME_UPDATES):
                continue
            with self.subTest(path=relative):
                self.check_reviewed_source(relative, old, new)

    def test_native_s2_review_rejects_mutations_and_unknown_baselines(self):
        for relative, (baselines, new, _) in compatibility.REVIEWED_NATIVE_S2_UPDATES.items():
            if relative in compatibility.REVIEWED_WINDOWS_SEH_UPDATES or relative in compatibility.REVIEWED_REALTIME_UPDATES:
                continue
            for old in baselines:
                with self.subTest(path=relative, baseline=old):
                    self.check_reviewed_source(relative, old, new)

    def test_windows_seh_review_rejects_mutations_and_unknown_baselines(self):
        for relative, (baselines, new, _) in compatibility.REVIEWED_WINDOWS_SEH_UPDATES.items():
            self.assertEqual(baselines, compatibility.REVIEWED_NATIVE_S2_UPDATES[relative][0])
            if relative in compatibility.REVIEWED_REALTIME_UPDATES:
                continue
            for old in baselines:
                with self.subTest(path=relative, baseline=old):
                    self.check_reviewed_source(relative, old, new)

    def test_math_review_rejects_mutations_and_unknown_baselines(self):
        for relative, (old, new) in compatibility.REVIEWED_MATH_UPDATES.items():
            if relative in compatibility.REVIEWED_CPU_VULKAN_UPDATES or relative in compatibility.REVIEWED_REALTIME_UPDATES:
                continue
            with self.subTest(path=relative):
                self.check_reviewed_source(relative, old, new)

    def test_cpu_vulkan_review_rejects_mutations_and_unknown_baselines(self):
        for relative, (old, new) in compatibility.REVIEWED_CPU_VULKAN_UPDATES.items():
            if relative in compatibility.REVIEWED_REALTIME_UPDATES:
                continue
            with self.subTest(path=relative):
                previous = (compatibility.REVIEWED_SOURCE_UPDATES.get(relative)
                            or compatibility.REVIEWED_MATH_UPDATES.get(relative))
                self.assertEqual(old, previous[0])
                self.check_reviewed_source(relative, old, new)

    def test_quic_review_rejects_mutations_and_unknown_baselines(self):
        for relative, (old, new, _) in compatibility.REVIEWED_QUIC_UPDATES.items():
            with self.subTest(path=relative):
                self.check_reviewed_source(relative, old, new)

    def test_realtime_review_rejects_mutations_and_unknown_baselines(self):
        for relative, (baselines, new, _) in compatibility.REVIEWED_REALTIME_UPDATES.items():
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
