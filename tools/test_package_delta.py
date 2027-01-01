from pathlib import Path
import unittest
from unittest.mock import patch

import package_delta as pack


class DeltaVersions(unittest.TestCase):
    def test_preview_order_matches_the_updater(self):
        versions = ['1.1.0', '1.1.1-preview.0', '1.1.1-preview.1', '1.1.1-preview.10', '1.1.1', '1.1.2-preview.1']
        for older, newer in zip(versions, versions[1:]):
            self.assertLess(pack.version_key(older), pack.version_key(newer))

    def test_rejects_invalid_versions(self):
        for value in ['1.1', 'v1.1.1', '1.01.1', '1.1.1-dev21', '1.1.1-preview.',
                      '1.1.1-preview.01', '1.1.1-preview.１', '1.1.1-preview.18446744073709551616']:
            with self.subTest(value=value), self.assertRaises(ValueError):
                pack.version_key(value)

    def test_rejects_downgrades_reinstalls_and_wrong_asset_names(self):
        for previous in ['1.1.1', '1.1.1-preview.2', '1.1.1-preview.1', '1.1.0']:
            builds = [(previous, b'old'), ('1.1.1-preview.1', b'new')]
            reason = 'Asset name' if previous == '1.1.0' else 'Expected an upgrade'
            with self.subTest(previous=previous), patch.object(pack, 'read_build', side_effect=builds):
                with self.assertRaisesRegex(ValueError, reason):
                    pack.package(Path('old'), Path('new'), Path('wrong.hdelta'))
