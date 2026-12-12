"""Carrier-only contract tests; actual product cases are run by batch_check.py."""
import copy
import unittest

from batch_check import verify_cases, verify_restart


def fixture():
    return dict(status='passed', controlled_sources_only_for_writes=True,
                regression39_count=50,
                regression39=dict(model_cases=19, file_cases=12, storage_cases=6, crash_cases=3,
                                  native_cases=10, fixture_bytes_preserved=True,
                                  foreground_preserved=True, input_desktop_preserved=True),
                desktop=dict(count=22, checks=[str(i) for i in range(22)], third_party_bytes_preserved=True,
                             two_desktop_adapter=True, watcher_stopped=True),
                migration=dict(count=3, checks=['a','b','c']),
                native=dict(count=54, checks=[str(i) for i in range(54)], restart_verified=True,
                            sc_close_default_processed=True, independent_hwnd_peak=3,
                            material_backend='system-accent'),
                system_desktop=dict(known_folders_resolved=True, snapshot_complete=True,
                                    entry_count=40, error_count=0, system_desktop_write='not_executed'))


class Contracts(unittest.TestCase):
    def test_exact_runtime_total_is_not_added_to_the_old_total_twice(self):
        self.assertEqual(verify_cases(fixture()), 129)

    def test_missing_and_repeated_cases_are_rejected(self):
        for section in ('desktop','migration','native'):
            for repeated in (False,True):
                value = fixture()
                if repeated:
                    value[section]['checks'][-1] = value[section]['checks'][0]
                else:
                    value[section]['checks'].pop()
                with self.assertRaises(ValueError):
                    verify_cases(value)

    def test_observation_is_separate_from_real_desktop_writes(self):
        value = fixture()
        value['system_desktop'].update(snapshot_complete=False, error_count=1)
        self.assertEqual(verify_cases(value), 129)
        value['system_desktop']['system_desktop_write'] = 'executed'
        with self.assertRaises(ValueError):
            verify_cases(value)

    def test_restart_requires_real_state_host_and_byte_results(self):
        write = dict(status='passed',mode='restart-write',state_sha256='0'*64)
        read = dict(status='passed',mode='restart-read',state_restored=True,
                    native_hosts_restored=True,bytes_preserved=True)
        verify_restart(write,read)
        for key in ('state_restored','native_hosts_restored','bytes_preserved'):
            broken = copy.deepcopy(read)
            broken[key] = False
            with self.assertRaises(ValueError):
                verify_restart(write,broken)


if __name__ == '__main__':
    unittest.main()
