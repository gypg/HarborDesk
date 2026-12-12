"""Carrier contracts; these do not count as Rust or native product cases."""
import copy
import json
import unittest
import batch_check as C

OLD = '0' * 64
NEW = '1' * 64


def probe(version, digest):
    return dict(version=version, sha256=digest, exit_code=0, natural_exit=True, job_active_before_close=0)


def installation():
    return dict(status='PASS', kind='actual_product47_to48_controlled_package',
        inputs=dict(old_sha256=OLD, new_sha256=NEW), old_probe=probe('0.6.0-preview.47', OLD),
        restored_probe=probe('0.6.0-preview.47', OLD), new_probe=probe('0.6.0-preview.48', NEW),
        install=dict(status='installed', backup_sha256=OLD, probe=probe('0.6.0-preview.48', NEW)),
        health_failure=dict(status='rolled_back'), sharing_violation=dict(status='rolled_back'),
        interrupted_recovery='rolled_back', profile_preserved=True, neighbor_preserved=True, old_binary_retained=True)


def handoff():
    return dict(status='PASS', forced_cleanup=False, desktop_closed=True, cleanup_errors=[],
        native_parent_natural_exit=True, helper_natural_exit=True, profile_preserved=True,
        profile_before_install={'sentinel': OLD}, profile_after_install={'sentinel': OLD},
        parent_identity=dict(identity_verified=True), helper_receipt=dict(status='installed',
        result=dict(status='installed', backup_sha256=OLD, probe=probe('0.6.0-preview.48', NEW))))


class Contracts(unittest.TestCase):
    def test_native_release_receipt_and_existing_pass_are_both_required(self):
        value = dict(native_case='explicit_download_cancel_enter_close_release', passed=True,
                     workers_released=2, visible=False)
        lines = [json.dumps(value), 'PASS hidden update panel: explicit check, version offers, failure recovery and close']
        self.assertEqual(C.verify_native(lines), value)
        for changed in (lines[:1], lines[1:], [*lines, 'unexpected output']):
            with self.assertRaises(ValueError):
                C.verify_native(changed)

    def test_incomplete_native_worker_or_visible_window_is_rejected(self):
        value = dict(native_case='explicit_download_cancel_enter_close_release', passed=True,
                     workers_released=2, visible=False)
        for field, changed in (('passed', False), ('workers_released', 1), ('visible', True)):
            current = dict(value)
            current[field] = changed
            with self.assertRaises(ValueError):
                C.verify_native([json.dumps(current),
                    'PASS hidden update panel: explicit check, version offers, failure recovery and close'])

    def test_exact_current_payload_and_all_failure_modes(self):
        C.verify_install(installation(), OLD, NEW)

    def test_wrong_or_old_payload_versions_are_rejected(self):
        value = installation()
        value['new_probe']['version'] = '0.6.0-preview.39'
        with self.assertRaises(ValueError):
            C.verify_install(value, OLD, NEW)

    def test_forced_probe_cleanup_and_changed_profile_are_rejected(self):
        for field in ('natural_exit', 'profile_preserved'):
            value = installation()
            if field == 'natural_exit':
                value['install']['probe'][field] = False
            else:
                value[field] = False
            with self.assertRaises(ValueError):
                C.verify_install(value, OLD, NEW)

    def test_actual_winhttp_content_and_join(self):
        value = dict(status='PASS', version='0.6.0-preview.48', transport='actual async WinHTTP over 127.0.0.1',
                     archive_sha256=OLD, received=123, prepared_binary_sha256=NEW,
                     content_and_hash_verified=True, server_joined=True)
        C.verify_transfer(value, OLD, 123, NEW)
        value['server_joined'] = False
        with self.assertRaises(ValueError):
            C.verify_transfer(value, OLD, 123, NEW)

    def test_verified_parent_and_natural_native_helper(self):
        C.verify_helper(handoff(), OLD, NEW)
        for field in ('native_parent_natural_exit', 'helper_natural_exit', 'desktop_closed'):
            value = handoff()
            value[field] = False
            with self.assertRaises(ValueError):
                C.verify_helper(value, OLD, NEW)

    def test_changed_helper_profile_and_backup_are_rejected(self):
        for kind in ('profile', 'backup'):
            value = handoff()
            if kind == 'profile':
                value['profile_after_install']['sentinel'] = NEW
            else:
                value['helper_receipt']['result']['backup_sha256'] = NEW
            with self.assertRaises(ValueError):
                C.verify_helper(value, OLD, NEW)


if __name__ == '__main__':
    unittest.main()
