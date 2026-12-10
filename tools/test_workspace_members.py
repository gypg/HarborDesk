import unittest

from workspace_members import require_members


class WorkspaceMembers(unittest.TestCase):
    def test_members_must_exist_in_the_source_tree(self):
        manifest = b'[workspace]\nmembers=["crates/a", "crates/b"]\ndefault-members=["crates/a"]\n'
        with self.assertRaisesRegex(ValueError,"crates/b/Cargo.toml"):
            require_members(manifest, ["Cargo.toml", "crates/a/Cargo.toml", "crates/b/src/lib.rs"])
        require_members(manifest, ["Cargo.toml", "crates/a/Cargo.toml", "crates/b/Cargo.toml"])

    def test_default_member_is_checked_separately(self):
        with self.assertRaisesRegex(ValueError,"crates/app"):
            require_members(b'[workspace]\nmembers=["crates/*"]\ndefault-members=["crates/app"]', ["crates/core/Cargo.toml"])


if __name__ == "__main__":
    unittest.main()
