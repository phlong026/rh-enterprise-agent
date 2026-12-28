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
        self.output = self.root / "交付"
        self.image = self.output / trial.DMG
        self.checksum = self.output / (trial.DMG + ".sha256")

    def fake_image(self):
        self.output.mkdir()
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

    def test_build_rejects_same_or_nested_paths_in_either_direction(self):
        child = self.output / "内层"
        for out, install in [(self.output, self.output), (self.output, child), (child, self.output),
                             (self.root / "Trial", self.root / "trial" / "copy")]:
            with self.subTest(output=out, install=install), patch.object(trial, "inspect_app") as inspect:
                inspect.side_effect = AssertionError("不应开始读应用")
                with self.assertRaisesRegex(trial.Failure, "试装目录"):
                    trial.build(self.root / trial.APP, out, install)
                inspect.assert_not_called()
                self.assertFalse(out.exists())

    def test_standalone_verification_rejects_nested_install_even_through_an_alias(self):
        self.fake_image()
        alias = self.root / "镜像位置"
        alias.symlink_to(self.output, target_is_directory=True)
        with patch.object(trial, "run") as run, self.assertRaisesRegex(trial.Failure, "试装目录"):
            trial.verify(self.image, alias / "试装")
        run.assert_not_called()

    def interrupted_build(self, output, fail_at, on_failure=None):
        real_link = trial.os.link
        linked = []

        def fake_run(*args):
            if args[:2] == (trial.HDI, "create"):
                args[-1].write_bytes(b"only a fixture")

        def interrupt(source, target):
            if len(linked) + 1 == fail_at:
                if on_failure:
                    on_failure(linked)
                raise OSError("模拟发布失败")
            real_link(source, target)
            linked.append((source, target))

        with patch.object(trial, "inspect_app"), patch.object(trial, "run", side_effect=fake_run), \
                patch.object(trial, "verify", return_value={"verified": True}), \
                patch.object(trial.os, "link", side_effect=interrupt):
            with self.assertRaisesRegex(OSError, "模拟发布失败"):
                trial.build(self.root / trial.APP, output, self.install)

    def test_partial_publish_rolls_back_only_created_links(self):
        for stop in (1, 2, 3):
            with self.subTest(stop=stop):
                folder = self.root / f"失败 {stop}"
                folder.mkdir()
                keep = folder / "原有材料.txt"
                keep.write_text("保留")
                self.interrupted_build(folder, stop)
                self.assertEqual(list(folder.iterdir()), [keep])
                self.assertEqual(keep.read_text(), "保留")

    def test_rollback_does_not_remove_replacements_or_follow_links(self):
        def replace(links):
            source, first = links[0]
            first.unlink()
            first.symlink_to(source)
            second = links[1][1]
            second.unlink()
            second.write_bytes(b"keep independent replacement")

        self.interrupted_build(self.output, 3, replace)
        self.assertTrue(self.image.is_symlink())
        self.assertEqual(self.checksum.read_bytes(), b"keep independent replacement")

    def test_rollback_preserves_in_place_edits(self):
        def edit(links):
            links[0][1].write_bytes(b"edited while publishing")

        self.interrupted_build(self.output, 3, edit)
        self.assertEqual(self.image.read_bytes(), b"edited while publishing")
        self.assertFalse(self.checksum.exists())

    def test_late_filename_conflict_preserves_the_other_file(self):
        self.output.mkdir()
        names = ("image", "checksum", "report")
        for name in names:
            (self.root / name).write_bytes(b"trial")
        original = self.output / "report"
        original.write_bytes(b"keep")
        with self.assertRaises(FileExistsError):
            trial.publish(self.root, self.output, names)
        self.assertEqual(list(self.output.iterdir()), [original])
        self.assertEqual(original.read_bytes(), b"keep")

    def test_rollback_reports_unremovable_files_and_continues_cleanup(self):
        self.output.mkdir()
        names = ("image", "checksum", "report")
        for name in names:
            (self.root / name).write_bytes(b"trial")
        (self.output / "report").write_bytes(b"keep")
        original_unlink = Path.unlink

        def deny_one(path):
            if path.name == "checksum":
                raise PermissionError("readonly")
            original_unlink(path)

        with patch.object(Path, "unlink", deny_one), self.assertRaisesRegex(trial.Failure, "checksum"):
            trial.publish(self.root, self.output, names)
        self.assertEqual({p.name for p in self.output.iterdir()}, {"checksum", "report"})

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
        self.assertFalse((self.output / (trial.DMG + ".json")).exists())


if __name__ == "__main__":
    unittest.main()
