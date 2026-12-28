"""Portable regression checks. A real DMG round trip remains a separate macOS test."""
import hashlib
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

import package_trial as trial


class TrialPackaging(unittest.TestCase):
    def setUp(self):
        root = TemporaryDirectory(prefix="中文 测试-")
        self.addCleanup(root.cleanup)
        self.root = Path(root.name).resolve()
        self.install = self.root / "试装"
        self.image = self.root / trial.DMG
        self.checksum = self.root / (trial.DMG + ".sha256")

    def fake_image(self):
        self.image.write_bytes(b"only a fixture")
        digest = hashlib.sha256(self.image.read_bytes()).hexdigest()
        self.checksum.write_text(digest + "  " + self.image.name + "\n")

    def test_build_will_not_overwrite_any_existing_output(self):
        for suffix in ("", ".sha256", ".json"):
            with self.subTest(suffix=suffix), patch.object(trial, "run") as run:
                output = self.root / ("build" + suffix)
                output.mkdir()
                original = output / (trial.DMG + suffix)
                original.write_bytes(b"keep")
                with self.assertRaises(FileExistsError):
                    trial.build(self.root / trial.APP, output, self.install)
                self.assertEqual(original.read_bytes(), b"keep")
                run.assert_not_called()

    def test_dangling_install_symlink_and_existing_directory_are_refused(self):
        self.fake_image()
        for target in [self.install, self.root / "指向空位置"]:
            if target == self.install:
                target.mkdir()
            else:
                target.symlink_to(self.root / "missing")
            with patch.object(trial, "run") as run, self.assertRaises(FileExistsError):
                trial.verify(self.image, target)
            run.assert_not_called()
        self.assertFalse((self.root / "missing").exists())

    def test_refuses_writing_to_applications_or_another_bundle(self):
        alias = self.root / "redirected"
        alias.symlink_to("/Applications", target_is_directory=True)
        for folder in (alias / "Trial", self.root / "Other.app" / "Contents", Path("/applications")):
            with self.assertRaises(trial.Failure):
                trial.destination(folder)

    def test_rejects_hash_mismatch_or_wrong_filename_before_mounting(self):
        self.fake_image()
        valid = self.checksum.read_text()
        for content in ("0" * 64 + valid[64:], valid.replace(self.image.name, "other.dmg"),
                        valid + valid):
            self.checksum.write_text(content)
            with patch.object(trial, "run") as run, self.assertRaises(trial.Failure):
                trial.verify(self.image, self.install)
            run.assert_not_called()
            self.assertFalse(self.install.exists())

    def test_mount_is_private_readonly_and_detached_after_error(self):
        self.fake_image()
        with patch.object(trial, "run") as run, patch.object(trial, "readonly", return_value=True), \
                patch.object(trial.os.path, "ismount", return_value=True):
            with self.assertRaisesRegex(RuntimeError, "模拟校验失败"):
                with trial.mounted(self.image, self.root) as mount:
                    self.assertEqual(mount.parent, self.root)
                    self.assertTrue(mount.is_dir())
                    raise RuntimeError("模拟校验失败")
            args = run.call_args_list[0].args
            self.assertEqual(args[:2], ("/usr/bin/hdiutil", "attach"))
            self.assertTrue({"-readonly", "-nobrowse", "-noautoopen"}.issubset(args))
            self.assertEqual(args[args.index("-mountpoint") + 1], mount)
            self.assertEqual(run.call_args_list[-1].args, ("/usr/bin/hdiutil", "detach", mount))
            self.assertFalse(mount.exists())

    def test_mount_failure_never_ejects_some_other_volume(self):
        with patch.object(trial, "run") as run, patch.object(trial.os.path, "ismount", return_value=False):
            with self.assertRaises(trial.Failure):
                with trial.mounted(self.image, self.root):
                    self.fail("must not inspect a non-mounted path")
            self.assertEqual(run.call_count, 1)

    def test_rejects_unlisted_material_and_links_in_app(self):
        app = self.root / trial.APP
        app.mkdir()
        good = app / "目录" / "已列明.txt"
        good.parent.mkdir()
        good.write_text("合成")
        trial.only_assets(app, {"目录/已列明.txt"})
        other = app / "未列明.pdf"
        other.write_bytes(b"private")
        with self.assertRaises(trial.Failure):
            trial.only_assets(app, {"目录/已列明.txt"})
        good.unlink()
        good.symlink_to(other)
        with self.assertRaises(trial.Failure):
            trial.only_assets(app, {"目录/已列明.txt", "未列明.pdf"})

    def volume_fixture(self):
        self.fake_image()
        image_root = self.root / "mounted"
        image_root.mkdir()
        (image_root / "Applications").symlink_to("/Applications", target_is_directory=True)
        (image_root / trial.README_NAME).write_text(trial.README)
        (image_root / trial.APP).mkdir()
        return image_root

    def test_extra_volume_content_is_rejected_before_copy(self):
        image_root = self.volume_fixture()
        (image_root / "多余资料.txt").write_text("应拒绝")
        with patch.object(trial, "run"), patch.object(trial, "mounted") as mounted, \
                patch.object(trial, "inspect_app") as inspect:
            mounted.return_value.__enter__.return_value = image_root
            with self.assertRaisesRegex(trial.Failure, "根目录"):
                trial.verify(self.image, self.install)
            inspect.assert_not_called()
        self.assertFalse(self.install.exists())

    def test_bad_applications_link_is_rejected_before_copy(self):
        image_root = self.volume_fixture()
        link = image_root / "Applications"
        link.unlink()
        link.symlink_to(self.root)
        with patch.object(trial, "run"), patch.object(trial, "mounted") as mounted:
            mounted.return_value.__enter__.return_value = image_root
            with self.assertRaisesRegex(trial.Failure, "安装链接"):
                trial.verify(self.image, self.install)
        self.assertFalse(self.install.exists())

    def test_installed_snapshot_mismatch_fails_and_is_never_released(self):
        image_root = self.volume_fixture()
        with patch.object(trial, "run"), patch.object(trial, "mounted") as mounted, \
                patch.object(trial, "inspect_app", side_effect=[{"sha": "a"}, {"sha": "b"}]):
            mounted.return_value.__enter__.return_value = image_root
            with self.assertRaisesRegex(trial.Failure, "副本"):
                trial.verify(self.image, self.install)
        self.assertFalse((self.root / (trial.DMG + ".json")).exists())


if __name__ == "__main__":
    unittest.main()
