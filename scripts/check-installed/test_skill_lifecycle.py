"""模拟两次独立进程的文件回执，使用随库样例与临时 SQLite，不启动桌面。"""
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import tempfile
import unittest
from unittest.mock import patch

import check_installed as qa
import skill_lifecycle as life

HERE = Path(__file__).resolve().parents[2] / "samples/trial-skills"


class LifecycleTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.result = self.base / "结果.json"
        self.calls = []
        self.platform = "darwin"
        self.change = lambda folder, row: None
        self.launcher = patch.object(life.supervisor, "run", side_effect=self.launch)
        self.launcher.start()
        self.addCleanup(self.launcher.stop)

    def fixture(self):
        src = self.base / ("合成副本.app" if self.platform == "darwin" else "合成安装")
        exe, runtime, node = qa.layout(self.platform)
        for name in qa.assets(self.platform):
            path = src / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"fixture")
        for name in ("weekly-v1/SKILL.md", "weekly-v2.zip", "needs-adaptation.zip"):
            shutil.copyfile(HERE / name, src / runtime / "samples/trial-skills" / name)
        files = {name[len(runtime):]: qa.digest(src / name) for name in qa.assets(self.platform)
                 if name.startswith(runtime) and name != runtime + "manifest.json"}
        (src / runtime / "manifest.json").write_text(json.dumps({
            "version": 1, "files": files, "platform": self.platform,
            "arch": "x64", "node_sha256": files[node],
        }), encoding="utf8")
        return src / exe

    def launch(self, argv, work, env, **kwargs):
        self.assertNotIn("SECRET", env)
        self.assertEqual(list(Path(env["PATH"]).iterdir()), [])
        self.assertTrue(Path(env["HOME"]).is_relative_to(work))
        self.assertTrue(Path(argv[-2]).is_relative_to(work.parent))
        self.assertNotIn("合成副本.app", argv[-2])
        self.calls.append(argv)
        first = len(self.calls) == 1
        self.assertEqual(argv[-1], "--trial-skill-check" if first else "--trial-skill-recheck=17")
        proof = Path(env["TMPDIR"]) / "Ronghe-Skill-Check-17"
        root = proof / qa.DATA_DIR
        db = root / "db/local/default.sqlite3"
        db.parent.mkdir(parents=True, exist_ok=True)
        initial = proof / "report.json"
        if not first:
            self.assertEqual(env["RH_TRIAL_SKILL_SHA256"], qa.digest(initial))
        info = life.bindings(HERE)
        identifier = info["id"]

        def snapshot(version, symbol):
            token = "act-" + symbol * 64
            return {**info[version], "activation_sha256": hashlib.sha256(token.encode()).hexdigest()}

        one, two, back = snapshot("v1", "a"), snapshot("v2", "b"), snapshot("v1", "c")
        rows = []
        for current, symbol in ([(one, "a")] if first else [(back, "c"), (two, "b")]):
            record = {k: current[k] for k in ("version", "digest")}
            token = "act-" + symbol * 64
            rows.append({**record, "source": "personal", "skill_id": identifier,
                         "activation_id": token, "pinned": True, "state": "standby" if symbol == "b" else "active",
                         "receipt": {**record, "skill_id": identifier, "request_id": token, "loaded_at": 1,
                                     "executor": "ronghe-office-rust", "policy": "office-data-only-v1"}})
            package = root / "skills/personal" / identifier
            package.mkdir(parents=True, exist_ok=True)
            name = current["digest"][7:] + (".zip" if symbol == "b" else ".md")
            shutil.copyfile(HERE / ("weekly-v2.zip" if symbol == "b" else "weekly-v1/SKILL.md"), package / name)
        conn = sqlite3.connect(db)
        try:
            conn.execute("CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT)")
            conn.execute("INSERT OR REPLACE INTO meta VALUES ('trial.skills.v1', ?)", (json.dumps(rows),))
            conn.commit()
        finally:
            conn.close()
        pid = 17 if first else 18
        report = {"schema": 1, "phase": "install" if first else "recheck", "pid": pid,
                  "os": "macos" if self.platform == "darwin" else "windows", "architecture": "x86_64",
                  "skill_id": identifier, "pinned": True, "name_conflict": True,
                  "db_sha256": qa.digest(db), "personal_versions": len(rows)}
        if first:
            report.update(active=one, pre_activation_blocked=True, duplicate_reused=True)
        else:
            report.update(first_pid=17, first_sha256=qa.digest(initial), restored=one,
                          upgraded=two, rollback=back, old_version_resolved=True,
                          placeholder_license_rejected=True,
                          rollback_guard=True, matched_version="2.0.0", adaptation_required=True,
                          restricted_sha256=info["restricted_sha256"])
        self.change(proof, report)
        (initial if first else proof / "recheck.json").write_text(json.dumps(report), encoding="utf8")
        return {"pid": pid, "exit_code": 0, "tree_empty": True, "stderr": "SECRET",
                "tracker": "synthetic", "duration_ms": 1, "processes": 1}

    def check(self, deny=False):
        self.calls.clear()
        exe = self.fixture()
        with patch.dict(os.environ, {"SECRET": "not-copied"}):
            life.verify(exe, self.result, deny, self.platform)
        return json.loads(self.result.read_text(encoding="utf8"))

    def test_macos_reopens_actual_receipt_in_empty_home_and_archives_no_paths(self):
        with patch.object(life, "deny_supported", return_value=True):
            result = self.check(True)
        self.assertIs(result["passed"], True)
        self.assertIsNone(result["network_requests"])
        self.assertEqual(result["first"]["active"], result["recheck"]["restored"])
        self.assertEqual(len(self.calls), 2)
        for cmd in self.calls:
            self.assertEqual(cmd[:3], ["/usr/bin/sandbox-exec", "-p", qa.DENY_NETWORK])
            self.assertFalse(Path(cmd[-2]).exists())
        for private in ("SECRET", str(self.base), "act-"):
            self.assertNotIn(private, json.dumps(result))

    def test_windows_is_two_native_processes_not_a_global_node_launcher(self):
        self.platform = "win32"
        result = self.check()
        self.assertIsNone(result["network_policy"])
        self.assertEqual(len(self.calls), 2)
        for cmd in self.calls:
            self.assertEqual(len(cmd), 2)
            self.assertEqual(Path(cmd[0]).name, "enterprise-agent.exe")

    def test_rejects_bad_evidence_and_unexpected_fields(self):
        for phase, key, value in [
            ("install", "pre_activation_blocked", 1), ("install", "personal_versions", 2),
            ("install", "pid", 18), ("install", "db_sha256", "a" * 64),
            ("recheck", "rollback_guard", False), ("recheck", "first_sha256", "b" * 64),
            ("recheck", "old_version_resolved", False), ("recheck", "matched_version", "1.0.0"),
            ("recheck", "raw_output", "SECRET"), ("recheck", "adaptation_required", False),
            ("recheck", "placeholder_license_rejected", False),
        ]:
            with self.subTest(key=key), self.assertRaises(qa.Failure):
                self.change = lambda _, row: row.update({key: value}) if row["phase"] == phase else None
                self.check()
            self.assertFalse(self.result.exists())

    def test_rejects_reused_activation_receipt_or_unbound_package(self):
        def mutate(proof, row):
            if row["phase"] == "recheck":
                row["rollback"]["activation_sha256"] = row["restored"]["activation_sha256"]
        self.change = mutate
        with self.assertRaises(qa.Failure):
            self.check()
        self.change = lambda proof, _: next((proof / qa.DATA_DIR / "skills/personal").glob("*/*.md")).write_bytes(b"changed")
        with self.assertRaises(qa.Failure):
            self.check()

    def test_never_overwrites_existing_report_or_changes_an_install(self):
        self.result.write_text("old", encoding="utf8")
        with self.assertRaises((OSError, qa.Failure)):
            self.check()
        self.assertEqual(self.result.read_text(encoding="utf8"), "old")
        self.assertFalse(self.calls)
        exe = self.fixture()
        with self.assertRaises(qa.Failure):
            life.verify(exe, exe.with_name("bad.json"), False, self.platform)
        self.assertFalse(self.calls)

    def test_unsupported_network_denial_stops_before_any_launch(self):
        with patch.object(life, "deny_supported", return_value=False), self.assertRaises(qa.Failure):
            self.check(True)
        self.assertFalse(self.calls)


if __name__ == "__main__":
    unittest.main()
