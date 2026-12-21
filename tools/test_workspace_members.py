import unittest

from workspace_members import require_consistent_declarations, require_members


class WorkspaceMembers(unittest.TestCase):
    def test_members_must_exist_in_the_source_tree(self):
        manifest = b'[workspace]\nmembers=["crates/a", "crates/b"]\ndefault-members=["crates/a"]\n'
        with self.assertRaisesRegex(ValueError,"crates/b/Cargo.toml"):
            require_members(manifest, ["Cargo.toml", "crates/a/Cargo.toml", "crates/b/src/lib.rs"])
        require_members(manifest, ["Cargo.toml", "crates/a/Cargo.toml", "crates/b/Cargo.toml"])

    def test_default_member_is_checked_separately(self):
        with self.assertRaisesRegex(ValueError,"crates/app"):
            require_members(b'[workspace]\nmembers=["crates/*"]\ndefault-members=["crates/app"]', ["crates/core/Cargo.toml"])

    def test_glob_members_accept_matching_manifests(self):
        manifest = b'[workspace]\nmembers=["crates/*"]\ndefault-members=["crates/app"]\n'
        require_members(
            manifest,
            ["Cargo.toml", "crates/app/Cargo.toml", "crates/core/Cargo.toml"],
        )

    def test_unlisted_manifests_and_implicit_path_dependencies_are_allowed(self):
        manifest = b'[workspace]\nmembers=["crates/a"]\ndefault-members=["crates/a"]\n'
        paths = [
            "Cargo.toml",
            "crates/a/Cargo.toml",
            "crates/implicit-path-dependency/Cargo.toml",
            "crates/unrelated-old-manifest/Cargo.toml",
        ]
        require_members(manifest, paths)
        require_consistent_declarations(manifest, manifest)

    def test_reports_worktree_members_not_yet_staged(self):
        old_members = [f"crates/member-{index:02d}" for index in range(45)]
        new_members = old_members + [f"crates/new-{index:02d}" for index in range(10)]

        def manifest(members):
            rows = ",\n".join(f'"{member}"' for member in members)
            return (
                f'[workspace]\nmembers=[\n{rows}\n]\n'
                'default-members=["crates/member-00"]\n'
            ).encode()

        with self.assertRaises(ValueError) as caught:
            require_consistent_declarations(manifest(old_members), manifest(new_members))
        message = str(caught.exception)
        self.assertIn("members", message)
        self.assertIn("crates/new-00", message)
        self.assertIn("crates/new-09", message)
        self.assertNotIn("crates/member-00", message)

    def test_default_member_changes_are_checked_separately(self):
        members = 'members=["crates/a"]\n'
        old = f'[workspace]\n{members}default-members=["crates/a"]\n'.encode()
        new = f'[workspace]\n{members}default-members=["crates/b"]\n'.encode()
        with self.assertRaisesRegex(ValueError, "default-members"):
            require_consistent_declarations(old, new)


if __name__ == "__main__":
    unittest.main()
