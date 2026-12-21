import io
import unittest
import zipfile

from rebuild_candidate import REQUIRED_FILES, check_tree


COMMIT = "1234567890abcdef1234567890abcdef12345678"


class CandidateArchiveTests(unittest.TestCase):
    def files(self, **overrides):
        files = {
            "Cargo.toml": (
                '[workspace]\nresolver = "2"\nmembers = ["crates/dock-preview"]\n'
                'default-members = ["crates/dock-preview"]\n'
            ).encode(),
            "Cargo.lock": b'version = 3\n',
            "crates/dock-preview/Cargo.toml": b'[package]\nname = "harbor-dock-preview"\n',
            "tools/build-public.ps1": b"param([switch]$Offline)\n",
            "docs/verification.json": b"{}\n",
        }
        files.update(overrides)
        return files

    def archive(self, files, comment=COMMIT):
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w", zipfile.ZIP_DEFLATED) as archive:
            archive.comment = comment.encode("ascii")
            for name, data in files.items():
                archive.writestr(name, data)
        return zipfile.ZipFile(io.BytesIO(buffer.getvalue()))

    def test_complete_archive_passes_with_commit_or_staged_tree_comment(self):
        for comment in (COMMIT, ""):
            with self.subTest(comment=comment), self.archive(self.files(), comment) as archive:
                check_tree(archive, comment)

    def test_rejects_each_missing_required_file(self):
        for required in REQUIRED_FILES:
            files = self.files()
            del files[required]
            with self.subTest(required=required), self.archive(files) as archive:
                with self.assertRaisesRegex(ValueError, "required"):
                    check_tree(archive, COMMIT)

    def test_rejects_missing_declared_workspace_member(self):
        files = self.files(
            **{
                "Cargo.toml": (
                    '[workspace]\nresolver = "2"\n'
                    'members = ["crates/dock-preview", "crates/missing"]\n'
                    'default-members = ["crates/dock-preview"]\n'
                ).encode()
            }
        )
        with self.archive(files) as archive:
            with self.assertRaisesRegex(ValueError, "workspace"):
                check_tree(archive, COMMIT)

    def test_build_guard_is_required_only_when_launcher_imports_it(self):
        old_launcher = b"param([switch]$Offline)\n"
        new_launcher = (
            b"Import-Module (Join-Path $PSScriptRoot 'BuildGuard.psm1') -Force\n"
        )
        with self.archive(self.files(**{"tools/build-public.ps1": old_launcher})) as archive:
            check_tree(archive, COMMIT)

        with self.archive(self.files(**{"tools/build-public.ps1": new_launcher})) as archive:
            with self.assertRaisesRegex(ValueError, "BuildGuard"):
                check_tree(archive, COMMIT)

        with self.archive(
            self.files(
                **{
                    "tools/build-public.ps1": new_launcher,
                    "tools/BuildGuard.psm1": b"function Test-Guard {}\n",
                }
            )
        ) as archive:
            check_tree(archive, COMMIT)


if __name__ == "__main__":
    unittest.main()
