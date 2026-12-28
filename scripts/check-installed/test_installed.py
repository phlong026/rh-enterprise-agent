"""Only synthetic fixtures. No installed app, network or package changes in unit tests."""
import copy
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

import check_installed as qa
import supervisor


def simple_archive(target, kind):
    content = {
        "recon": {"xl/workbook.xml": "", "xl/worksheets/sheet1.xml": "净差合计 SUM(F2:F5) -80.00"},
        "weekly": {"ppt/presentation.xml": "", **{
            f"ppt/slides/slide{i}.xml": "本期完成率 74% 较计划 -5 个百分点" if i == 2 else f"第{i}页"
            for i in range(1, 7)
        }},
        "minutes": {"word/document.xml": "复核门窗到货清单 小林 2026-12-29 庭院铺装样板照片 待补"},
    }[kind]
    with zipfile.ZipFile(target, "w") as z:
        for part, text in {"[Content_Types].xml": "", "_rels/.rels": "", **content}.items():
            z.writestr(part, f"<root>{text}</root>")
        if kind == "weekly":
            for i in [1, 2]:
                z.writestr(f"ppt/media/image{i}.png", b"\x89PNG\r\n\x1a\n" + bytes([i]))


class ConsoleTests(unittest.TestCase):
    def test_installed_skill_checks_are_native_only_and_allow_one_pid(self):
        app = r"C:\Program Files\enterprise-agent.exe"
        for arg in ("--trial-skill-check", "--trial-skill-recheck=71"):
            self.assertEqual(supervisor.windows_command([app, arg]), f'"{app}" {arg}')
            self.assertEqual(supervisor.job_count(lambda: (1, 0), arg, 0), 1)
            with self.assertRaises(RuntimeError):
                supervisor.job_count(lambda: (2, 0), arg, 0)
        for suffix in ("", "0", "00", "01", "-7", "../1", "+3", "３", "4294967296"):
            with self.assertRaises(ValueError):
                supervisor.windows_command([app, "--trial-skill-recheck=" + suffix])

    def test_windows_job_waits_for_accounting_to_settle_and_checks_total(self):
        stale = iter([(15, 1), (15, 0)])
        with patch.object(supervisor.time, "sleep") as sleep:
            self.assertEqual(supervisor.job_count(lambda: next(stale), "--trial-smoke", 0), 15)
            sleep.assert_called_once()
        self.assertEqual(supervisor.job_count(lambda: (1, 0), "--trial-recheck=777", 0), 1)
        self.assertEqual(supervisor.job_count(lambda: (1, 0), "--trial-smoke", 2), 1)
        self.assertEqual(supervisor.job_count(lambda: (2, 0), "--trial-smoke", 0), 2)
        for flag, total in [("--trial-smoke", 1), ("--trial-recheck=777", 2), ("--trial-recheck=777", 3)]:
            with self.assertRaisesRegex(RuntimeError, "total=" + str(total)):
                supervisor.job_count(lambda: (total, 0), flag, 0)
        with self.assertRaisesRegex(RuntimeError, "active=1"):
            supervisor.job_count(lambda: (20, 1), "--trial-smoke", 0, grace=0)

    def test_chinese_evidence_log_on_a_redirected_windows_code_page(self):
        result = subprocess.run(
            [sys.executable, "-B", qa.__file__, "--help"],
            env={**os.environ, "PYTHONIOENCODING": "cp1252"},
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=20, check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr[-300:])
        self.assertIn("新证据目录", result.stdout.decode("utf-8"))


class InstalledTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.proof = self.root / "独立 任务"
        self.out = self.proof / "com.ronghe.enterprise-agent" / "artifacts"
        self.out.mkdir(parents=True)
        self.report = {"os": "macos", "architecture": "aarch64", "verified": True,
                       "negative_cases": 6, "artifacts": []}
        self.report["negative_evidence"] = [
            dict(case="B", status="review", can_finalize=False, publish_intents=0, needs_review=True,
                 net_difference_cents=None, group_status="needs_review", flow_rows=[3, 5], ledger_rows=[3]),
            *(dict(case=f"E{i}", status="failed", can_finalize=False, publish_intents=0, column=column, row=row)
              for i, (column, row) in enumerate([("金额", 1), ("币种", 3), ("单据号", 2),
                                                  ("金额", 2), ("日期", 2)], start=1)),
        ]
        for i, (kind, name) in enumerate(qa.FILES.items()):
            file = self.out / name
            simple_archive(file, kind)
            self.report["artifacts"].append({
                "file": name, "kind": kind, "verified": True, "model": None, "version": "1.0.0",
                "receipt": "receipt-" + str(i) * 64, "sha256": hashlib.sha256(file.read_bytes()).hexdigest(),
                "skill_id": "personal-" + "a" * 32 if kind == "weekly" else "builtin-" + kind,
                "skill_digest": "sha256:" + "b" * 64,
            })

    def check(self, report):
        (self.proof / "report.json").write_text(json.dumps(report), encoding="utf8")
        return qa.verify_report(self.proof, "macos", "aarch64")

    def test_requires_native_receipts_and_real_office_parts(self):
        self.assertEqual(set(self.check(self.report)), {"recon", "weekly", "minutes"})
        for field, value in [("verified", 1), ("os", "windows"), ("architecture", "x86_64"),
                             ("negative_cases", 5), ("artifacts", self.report["artifacts"][:2])]:
            with self.subTest(field=field), self.assertRaises(qa.Failure):
                self.check(dict(self.report, **{field: value}))
        for field, value in [("kind", "weekly"), ("file", "../../真实资料.xlsx"), ("verified", 1),
                             ("sha256", "0"*64), ("model", "online"), ("receipt", ""),
                             ("skill_id", "builtin-weekly"), ("skill_digest", "sha256:bad")]:
            changed = copy.deepcopy(self.report)
            changed["artifacts"][0][field] = value
            with self.subTest(field=field), self.assertRaises(qa.Failure):
                self.check(changed)
        changed = copy.deepcopy(self.report)
        changed["artifacts"][0] = changed["artifacts"][1]
        with self.assertRaises(qa.Failure):
            self.check(changed)
        changed = copy.deepcopy(self.report)
        changed["artifacts"][2]["receipt"] = changed["artifacts"][0]["receipt"]
        with self.assertRaises(qa.Failure):
            self.check(changed)

    def test_both_platforms_require_each_negative_case_not_only_the_total(self):
        for platform, arch in (("macos", "aarch64"), ("windows", "x86_64")):
            report = dict(self.report, os=platform, architecture=arch)
            for evidence in [report["negative_evidence"], None, [], report["negative_evidence"][:-1],
                             [report["negative_evidence"][0]] * 6, report["negative_evidence"][::-1]]:
                with self.subTest(platform=platform, evidence=evidence):
                    altered = dict(report, negative_evidence=evidence)
                    if evidence is None:
                        del altered["negative_evidence"]
                    (self.proof / "report.json").write_text(json.dumps(altered), encoding="utf8")
                    if evidence is report["negative_evidence"]:
                        self.assertEqual(set(qa.verify_report(self.proof, platform, arch)), set(qa.FILES))
                    else:
                        with self.assertRaises(qa.Failure):
                            qa.verify_report(self.proof, platform, arch)

    def test_negative_evidence_rejects_wrong_fields_types_and_unredacted_values(self):
        for i, key, value in [
            (0, "status", "failed"), (0, "needs_review", 1), (0, "net_difference_cents", 0),
            (0, "flow_rows", [5, 3]), (0, "ledger_rows", [3.0]), (0, "group_status", "matched"),
            (1, "row", True), (1, "column", "币种"), (2, "row", 2), (3, "column", "金额"),
            (4, "row", 1), (5, "row", 3), (5, "status", "review"), (3, "error", "不应归档"),
        ] + [(i, field, wrong) for i in range(6) for field, wrong in [
            ("publish_intents", False), ("publish_intents", 1), ("can_finalize", True), ("can_finalize", 0),
        ]]:
            changed = copy.deepcopy(self.report)
            changed["negative_evidence"][i][key] = value
            with self.subTest(i=i, key=key, value=value), self.assertRaises(qa.Failure):
                self.check(changed)
        changed = copy.deepcopy(self.report)
        del changed["negative_evidence"][0]["net_difference_cents"]
        with self.assertRaises(qa.Failure):
            self.check(changed)
        with self.assertRaises(qa.Failure):
            self.check(dict(self.report, negative_cases=6.0))

    def test_fails_if_hash_matches_wrong_document_or_invalid_xml(self):
        for row in self.report["artifacts"]:
            path = self.out / row["file"]
            for data in (b"not ooXML", b"<bad"):
                with zipfile.ZipFile(path, "w") as z:
                    z.writestr("[Content_Types].xml", data)
                    z.writestr("_rels/.rels", "<root/>")
                row["sha256"] = qa.digest(path)
                with self.assertRaises(qa.Failure):
                    self.check(self.report)
            simple_archive(path, row["kind"])
            row["sha256"] = qa.digest(path)

    def test_fails_if_synthetic_values_are_removed_despite_correct_hash(self):
        for row in self.report["artifacts"]:
            path = self.out / row["file"]
            with zipfile.ZipFile(path) as z:
                content = [(item, z.read(item)) for item in z.namelist()]
            with zipfile.ZipFile(path, "w") as z:
                for name, data in content:
                    z.writestr(name, b"<root/>" if name.endswith(".xml") else data)
            row["sha256"] = qa.digest(path)
            with self.assertRaises(qa.Failure):
                self.check(self.report)
            simple_archive(path, row["kind"])
            row["sha256"] = qa.digest(path)

    def test_isolated_paths_and_no_ambient_runtime_or_credentials(self):
        env = qa.isolated_env(self.root / "隔离 目录")
        self.assertEqual(list(Path(env["PATH"]).iterdir()), [])
        for variable in ("HOME", "USERPROFILE", "TMP", "TEMP", "TMPDIR", "APPDATA", "LOCALAPPDATA"):
            self.assertTrue(Path(env[variable]).is_relative_to(self.root))
        self.assertFalse({"NODE_OPTIONS", "NODE_PATH", "HTTP_PROXY", "OPENAI_API_KEY"}.intersection(env))
        self.assertEqual(env["TMPDIR"], env["TEMP"])

    def test_untrusted_manifest_paths_and_changed_inputs_are_rejected(self):
        base = self.root / "已安装"
        runtime = base / "runtime"
        for name in qa.assets("win32"):
            item = base / name
            item.parent.mkdir(parents=True, exist_ok=True)
            item.write_bytes(name.encode())
        manifest = {"version": 1, "node_version": "v24.0.0", "arch": "x64", "platform": "win32",
                    "node_sha256": qa.digest(runtime / "node.exe"), "files": {
                        item.relative_to(runtime).as_posix(): qa.digest(item)
                        for item in runtime.rglob("*") if item.is_file() and item.name != "manifest.json"}}
        index = runtime / "manifest.json"
        index.write_text(json.dumps(manifest), encoding="utf8")
        original = qa.snapshot(base, "win32")
        self.assertEqual(original, qa.snapshot(base, "win32"))
        (base / "私有文件.txt").write_text("不可复制", encoding="utf8")
        staged = self.root / "临时"
        qa.stage(base, staged, original, skip="runtime/node.exe")
        self.assertFalse((staged / "runtime/node.exe").exists())
        self.assertFalse((staged / "私有文件.txt").exists())
        self.assertEqual(original, qa.snapshot(base, "win32"))
        manifest["files"]["../私有文件.txt"] = "a" * 64
        index.write_text(json.dumps(manifest), encoding="utf8")
        with self.assertRaises(qa.Failure):
            qa.snapshot(base, "win32")
        del manifest["files"]["../私有文件.txt"]
        index.write_text(json.dumps(manifest), encoding="utf8")
        (runtime / "samples/A_流水.csv").write_bytes(b"changed")
        with self.assertRaises(qa.Failure):
            qa.snapshot(base, "win32")

    def test_missing_components_require_specific_failure_no_report_or_download(self):
        case = {"exit_code": 2, "tree_empty": True, "stderr": "安装自检失败，" + qa.MISSING}
        qa.check_missing(case, self.root / "空目录", "darwin")
        for key, value in [("exit_code", 1), ("exit_code", 0), ("tree_empty", False),
                           ("stderr", "Bad executable"), ("stderr", "")]:
            with self.subTest(key=key), self.assertRaises(qa.Failure):
                qa.check_missing(dict(case, **{key: value}), self.root / "空目录", "darwin")
        self.check(self.report)
        with self.assertRaises(qa.Failure):
            qa.check_missing(case, self.root, "darwin")

    def test_extra_workflow_receipts_must_be_bound_and_confirmed(self):
        row = {"kind": "weekly", "batch": {
            "actions": ["检查"] * 8, "digest": "e"*64, "rejected": "",
            "completed": [{"label": "已确认", "receipt": str(i)*64} for i in range(8)],
            "checklist": ["确认偏差", "现场核对"], "confirmed": True}}
        qa.verify_batch(row)
        for kind, count in (("minutes", 5), ("recon", 7)):
            record = copy.deepcopy(row)
            record["kind"] = kind
            for key in ("actions", "completed"):
                record["batch"][key] = record["batch"][key][:count]
            qa.verify_batch(record)
            record["batch"]["confirmed"] = False
            with self.assertRaises(qa.Failure):
                qa.verify_batch(record)
        for key, value in [("confirmed", False), ("checklist", []), ("digest", "wrong"),
                           ("completed", row["batch"]["completed"][:-1])]:
            with self.subTest(key=key), self.assertRaises(qa.Failure):
                qa.verify_batch(dict(row, batch=dict(row["batch"], **{key: value})))
        row["batch"]["completed"][0]["receipt"] = "unbound"
        with self.assertRaises(qa.Failure):
            qa.verify_batch(row)

    def test_refuses_reusing_evidence_or_writing_inside_source(self):
        source = self.root / "原件"
        source.mkdir()
        old = self.root / "历史证据"
        old.mkdir()
        keep = old / "audit.json"
        keep.write_text("preserve", encoding="utf8")
        for dest in [source / "新建", old]:
            with self.assertRaises(qa.Failure):
                qa.evidence_dir(source, dest)
        self.assertEqual(keep.read_text(encoding="utf8"), "preserve")
        self.assertEqual(list(source.iterdir()), [])

    def test_pack_id_and_digest_match_the_exact_selected_sample(self):
        base = Path(__file__).resolve().parents[2] / "samples" / "trial-skills"
        path = base / "weekly-v1" / "SKILL.md"
        skill, digest = qa.skill_binding(path, "site-weekly")
        self.assertEqual(skill, "personal-b43125603258745ef3152f6cfc27ef50")
        self.assertEqual(digest, "sha256:" + hashlib.sha256(
            ("SKILL.md\x01" + qa.digest(path) + "\x02").encode()).hexdigest())
        with self.assertRaises(qa.Failure):
            qa.skill_binding(path, "minutes-check")
        self.check(self.report)
        with self.assertRaises(qa.Failure):
            qa.verify_report(self.proof, "macos", "aarch64", bindings={"weekly": (skill, digest)})

    def test_windows_install_receipt_checks_hash_of_app_and_runtime_and_install_root(self):
        app = self.root / "已安装"
        app.mkdir()
        product = "com.ronghe.enterprise-agent.windows-trial"
        names = {"enterprise-agent.exe": "a"*64, "runtime/node.exe": "f"*64}
        files = {"product": product, "arch": "x64", "format": 1, "files": [
            {"name": name, "sha256": digest} for name, digest in names.items()]}
        manifest = app / "trial-files.json"
        manifest.write_text(json.dumps(files), encoding="utf8")
        receipt = {"product": product, "directory": str(app), "manifest": qa.digest(manifest)}
        path = app / "trial-install.json"
        path.write_text(json.dumps(receipt), encoding="utf8")
        qa.verify_windows_install(app, names)
        with self.assertRaises(qa.Failure):
            qa.verify_windows_install(app, dict(names, **{"enterprise-agent.exe": "b"*64}))
        for key, value in (("directory", str(self.root)), ("manifest", "0"*64)):
            path.write_text(json.dumps(dict(receipt, **{key: value})), encoding="utf8")
            with self.assertRaises(qa.Failure):
                qa.verify_windows_install(app, names)

    def test_release_mode_rejects_an_older_bundle_even_with_valid_program(self):
        skills = self.root / "trial-skills"
        for name in ("recon", "weekly-v1", "minutes"):
            path = skills / name
            path.mkdir(parents=True)
            (path / "SKILL.md").write_text("普通说明", encoding="utf8")
        self.assertFalse(qa.workflow_present(skills, False))
        with self.assertRaises(qa.Failure):
            qa.workflow_present(skills, True)
        (skills / "weekly-v1/SKILL.md").write_text("```ronghe-workflow\n[]\n```", encoding="utf8")
        with self.assertRaises(qa.Failure):
            qa.workflow_present(skills, False)

    def test_windows_launch_is_limited_to_bundled_check_and_original_report(self):
        from pathlib import PureWindowsPath
        exe = PureWindowsPath(r"C:\安装 目录\enterprise-agent.exe")
        for args in [[exe], [exe, "--trial-smoke", "x"], [exe, "--trial-recheck=01"],
                     [exe.with_name("other.exe"), "--trial-smoke"], [exe, "--trial-ui-model"]]:
            with self.assertRaises(ValueError):
                supervisor.windows_command([str(arg) for arg in args])
        self.assertEqual(supervisor.windows_command([str(exe), "--trial-recheck=456"]),
                         f'"{exe}" --trial-recheck=456')
        self.assertEqual(supervisor.windows_block({"TMP": "试 用", "PATH": "空目录"}),
                         "PATH=空目录\0TMP=试 用\0\0")
        for invalid in ({"a=b": "value"}, {"PATH": "a\0b"}, {"TMP": "1", "tmp": "2"}):
            with self.assertRaises(ValueError):
                supervisor.windows_block(invalid)

    def test_recheck_windows_whitelists_only_one_canonical_pid(self):
        for bad in ("", "0", "01", "+1", "-1", "1/../2", "２", "123 ", "1" * 99, "4294967296"):
            self.assertFalse(supervisor.is_recheck("--trial-recheck=" + bad))
        self.assertTrue(supervisor.is_recheck("--trial-recheck=1234"))
        self.assertFalse(supervisor.is_recheck("--trial-smoke"))
        self.assertFalse(supervisor.is_recheck("1234"))

    def test_recheck_is_a_new_process_with_the_same_locked_down_workspace(self):
        work = self.root / "第一次"
        env = qa.isolated_env(work)
        first = {"pid": 101}
        proof = Path(env["TMPDIR"]) / "Ronghe-Trial-Check-101"
        for i, row in enumerate(self.report["artifacts"]):
            row.update(task_id="check-" + str(i) * 64, revision=1, request_id="publish-" + str(i) * 64)
        self.check(self.report)
        self.proof.rename(proof)
        db = proof / qa.DATA_DIR / "db/local/default.sqlite3"
        db.parent.mkdir(parents=True)
        db.write_bytes(b"old db")
        first["report_sha256"] = qa.digest(proof / "report.json")
        command = ["sandbox-exec", "-p", qa.DENY_NETWORK, "app", "--trial-smoke"]
        success = dict(exit_code=0, tree_empty=True, stderr="absolute paths", pid=102)
        with patch.object(supervisor, "run", return_value=success.copy()) as run:
            result = qa.check_restart(command, work, env, first, proof)
            self.assertEqual(result["pid"], 102)
            self.assertEqual(result["original_pid"], 101)
            self.assertTrue(result["unchanged"])
            self.assertEqual(len(result["receipts"]), 3)
            self.assertNotIn("stderr", result)
            run.assert_called_once_with(command[:-1] + ["--trial-recheck=101"], work,
                                        dict(env, RH_TRIAL_REPORT_SHA256=first["report_sha256"]))
            self.assertNotIn("RH_TRIAL_REPORT_SHA256", env)
        for key, value in [("exit_code", 2), ("tree_empty", False)]:
            with patch.object(supervisor, "run", return_value=dict(success, **{key: value})):
                with self.assertRaises(qa.Failure):
                    qa.check_restart(command, work, env, first, proof)
        with patch.object(supervisor, "run", side_effect=lambda *_: (db.write_bytes(b"changed"), success)[1]):
            with self.assertRaises(qa.Failure):
                qa.check_restart(command, work, env, first, proof)

    def test_recheck_does_not_accept_missing_or_duplicated_task_identity(self):
        for i, row in enumerate(self.report["artifacts"]):
            row.update(task_id="check-" + str(i) * 64, revision=1, request_id="publish-" + str(i) * 64)
        for key, wrong in (("task_id", "check-" + "2"*64), ("request_id", "publish-" + "2"*64),
                           ("task_id", "check-false"), ("request_id", ""), ("revision", True), ("revision", 2)):
            bad = copy.deepcopy(self.report)
            bad["artifacts"][0][key] = wrong
            with self.subTest(field=key), self.assertRaises(qa.Failure):
                qa.restart_receipts(bad)

    @unittest.skipUnless(sys.platform == "darwin", "macOS 进程组")
    def test_supervisor_flags_a_live_child_after_parent_exit(self):
        env = qa.isolated_env(self.root / "独立")
        program = ("import subprocess,sys; subprocess.Popen([sys.executable,'-I','-c',"
                   "'import time;time.sleep(5)'])")
        with self.assertRaisesRegex(RuntimeError, "仍有子进程"):
            supervisor.run([sys.executable, "-I", "-c", program], self.root, env, timeout=5)

    @unittest.skipUnless(sys.platform == "darwin", "macOS 进程组")
    def test_mac_group_exits_and_timeout_is_not_success(self):
        env = qa.isolated_env(self.root / "独立")
        result = supervisor.run([sys.executable, "-I", "-c", "pass"], self.root, env, timeout=5)
        self.assertEqual(result["exit_code"], 0)
        self.assertTrue(result["tree_empty"])
        with self.assertRaises(TimeoutError):
            supervisor.run([sys.executable, "-I", "-c", "import time;time.sleep(5)"],
                           self.root, env, timeout=.1)


if __name__ == "__main__":
    unittest.main()
