"""AC02B 安装观察器。固定临时样例和启动替身，不运行用户程序。"""
import ctypes
from ctypes import wintypes
import json
from pathlib import Path
import shutil
import tempfile
import unittest
from unittest.mock import Mock, patch

import check_installed as qa
import supervisor

ROOT = Path(__file__).resolve().parents[2]
FLAG = "--trial-interruption"


class InterruptionTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.base = Path(work.name).resolve()
        self.out = self.base / "中断报告.json"
        self.platform = "darwin"
        self.change = lambda folder, row, process: None
        mock = patch.object(supervisor, "run", side_effect=self.launch)
        self.run_mock = mock.start()
        self.addCleanup(mock.stop)

    def installed(self):
        source = self.base / ("安装样本.app" if self.platform == "darwin" else "安装目录")
        exe, runtime, node = qa.layout(self.platform)
        for name in qa.assets(self.platform):
            target = source / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(b"fixture")
        for rel, src in [("agent-host.mjs", "packages/agent-host/agent-host.mjs"),
                         ("samples/A_流水.csv", "samples/A_流水.csv")]:
            shutil.copyfile(ROOT / src, source / runtime / rel)
        files = {name[len(runtime):]: qa.digest(source / name) for name in qa.assets(self.platform)
                 if name.startswith(runtime) and name != runtime + "manifest.json"}
        (source / runtime / "manifest.json").write_text(json.dumps({
            "version": 1, "platform": self.platform, "arch": "x64",
            "node_sha256": files[node], "files": files}), encoding="utf8")
        if self.platform == "win32":
            hashes = qa.snapshot(source, self.platform)
            manifest = source / "trial-files.json"
            product = "com.ronghe.enterprise-agent.windows-trial"
            manifest.write_text(json.dumps({"product": product, "format": 1, "arch": "x64",
                "files": [{"name": k, "sha256": v} for k, v in hashes.items()]}), encoding="utf8")
            (source / "trial-install.json").write_text(json.dumps({"product": product,
                "manifest": qa.digest(manifest), "directory": str(source)}), encoding="utf8")
        return source / exe

    def launch(self, argv, work, env, timeout):
        self.assertEqual(len(argv), 2)
        self.assertTrue(Path(argv[0]).is_relative_to(work.parent))
        self.assertEqual(argv[1], FLAG)
        self.assertEqual(list(Path(env["PATH"]).iterdir()), [])
        self.assertTrue(Path(env["HOME"]).is_relative_to(work))
        self.assertNotIn("NODE_OPTIONS", env)
        self.assertLessEqual(timeout, 60)
        root = Path(env["TMPDIR"]) / "Ronghe-Interrupt-100"
        sample = root / "worker/A_流水.csv"
        sample.parent.mkdir(parents=True)
        shutil.copyfile(ROOT / "samples/A_流水.csv", sample)
        windows = self.platform == "win32"
        report = {"schema": 1, "os": "windows" if windows else "macos", "arch": "x86_64",
                  "pid": 100, "child_pid": 108, "tool": "inspect_table_header", "status": "interrupted",
                  "message": "本机工具执行中断，未重试。", "start_events": 1, "spawn_count": 1,
                  "replay_blocked": True, "writes": 0, "input_sha256": qa.digest(sample)}
        result = {"pid": 100, "exit_code": 0, "tree_empty": True, "duration_ms": 50,
                  "tracker": "windows-job-object" if windows else "macos-process-group",
                  "stderr": "RH_PRIVATE_log"}
        if windows:
            result["processes"] = 2
            result["observed_node"] = 108
            result["system_console"] = False
        self.change(root, report, result)
        (root / "report.json").write_text(json.dumps(report), encoding="utf8")
        return result

    def test_windows_only_allows_the_exact_check_one_app_one_child_and_no_survivors(self):
        exe = r"C:\Program Files\enterprise-agent.exe"
        self.assertEqual(supervisor.windows_command([exe, FLAG]), f'"{exe}" {FLAG}')
        for args in [[exe, FLAG+"=17"], [exe, FLAG, "extra"], ["cmd.exe", FLAG]]:
            with self.assertRaises(ValueError):
                supervisor.windows_command(args)
        self.assertEqual(supervisor.job_count(lambda: (2, 0), FLAG, 0, children={108: "node"}), 2)
        for counts in [(1, 0), (3, 0), (2, 1)]:
            with self.assertRaises(RuntimeError):
                supervisor.job_count(lambda: counts, FLAG, 0, grace=0)

    def test_only_job_counts_and_known_failures_can_reach_the_ci_log(self):
        import interruption
        with self.assertRaises(RuntimeError) as caught:
            supervisor.job_count(lambda: (1, 0), FLAG, 2, grace=0)
        self.assertEqual(interruption.diagnostic(caught.exception),
                         "Windows 作业进程未通过核对 mode=interruption total=1 active=0 exit=2")
        self.assertEqual(interruption.diagnostic(RuntimeError("RH_PRIVATE_log")), "RuntimeError")
        self.assertEqual(interruption.diagnostic(OSError("RH_PRIVATE_log")), "OSError")
        self.assertEqual(interruption.diagnostic(qa.Failure("验收进程未正常结束")), "验收进程未正常结束")

    def test_job_observer_classifies_only_the_exact_runtime_and_system_console(self):
        exe = r"C:\试用 目录\enterprise-agent.exe"
        classify = lambda name: supervisor.image_role(name, exe, r"C:\Windows")
        self.assertEqual(classify(r"C:\试用 目录\runtime\node.exe"), "node")
        self.assertEqual(classify(r"c:\WINDOWS\system32\conhost.EXE"), "console")
        for other in [r"C:\outside\node.exe", r"C:\试用 目录\conhost.exe",
                      r"C:\Windows\System32\cmd.exe", r"C:\Windows\System32\untrusted\conhost.exe"]:
            self.assertEqual(classify(other), "other")

    def test_console_requires_separate_evidence_and_never_masks_a_second_worker(self):
        node = {108: "node"}
        both = {**node, 304: "console"}
        for children in (node, both):
            total = 1 + len(children)
            self.assertEqual(supervisor.job_count(lambda: (total, 0), FLAG, 0, grace=0,
                                                  children=children), total)
        for total, children in [(3, node), (2, {}), (3, {**node, 302: "node"}),
                                (3, {**node, 300: "other"}), (4, {**both, 301: "console"}),
                                (2, {108: "console"}), (2, both)]:
            with self.assertRaises(supervisor.JobCountError):
                supervisor.job_count(lambda: (total, 0), FLAG, 0, grace=0, children=children)

    def test_each_child_is_rechecked_against_the_owned_job_before_identification(self):
        kernel, close = Mock(), Mock()
        kernel.OpenProcess.side_effect = lambda access, inheritable, pid: pid + 1000
        def query(job, kind, out, size, used):
            self.assertEqual((job, kind), (73, 3))
            ids = [123, 217, 344, 456]
            out._obj.assigned = out._obj.size = len(ids)
            out._obj.ids[:len(ids)] = ids
        def member(handle, job, result):
            self.assertEqual(job, 73)
            result._obj.value = handle != 1456
            return True
        kernel.IsProcessInJob.side_effect = member
        def identify(handle, flags, dest, length):
            dest.value = {1217: r"C:\试用\runtime\node.exe", 1344: r"C:\Windows\System32\conhost.exe"}[handle]
            return True
        kernel.QueryFullProcessImageNameW.side_effect = identify
        observed, poll = supervisor._observe_windows_job(kernel, wintypes, query, close, 73, 123,
                                                         r"C:\试用\enterprise-agent.exe", r"C:\Windows")
        poll()
        poll()
        self.assertEqual(observed, {217:"node", 344:"console"})
        self.assertEqual(kernel.QueryFullProcessImageNameW.call_count, 2)
        self.assertEqual([call.args for call in close.call_args_list], [(1217,), (1344,), (1456,), (1456,)])
        for call in kernel.OpenProcess.call_args_list:
            self.assertEqual(call.args[:2], (0x1000, False))
            self.assertIn(call.args[2], (217, 344, 456))

    def test_observed_worker_must_match_reported_pid_even_when_job_is_empty(self):
        self.platform = "win32"
        exe = self.installed()
        self.change = lambda root, row, p: p.update(observed_node=115)
        with self.assertRaises(qa.Failure):
            self.verify(exe)
        self.change = lambda root, row, p: p.update(processes=3, system_console=True)
        self.verify(exe)
        result = qa.read_object(self.out)
        self.assertEqual(result["processes"], 3)
        self.assertIs(result["system_console"], True)
        self.assertEqual(result["observed_node"], result["host"]["child_pid"])

    def test_failed_process_exposes_only_the_last_completed_stage(self):
        import interruption
        self.platform = "win32"
        exe = self.installed()
        def fail(argv, work, env, timeout):
            temp = Path(env["TMPDIR"]) / "Ronghe-Interrupt-904" / "worker"
            temp.mkdir(parents=True)
            (temp / "A_流水.csv").write_bytes(b"RH_PRIVATE_log")
            supervisor.job_count(lambda: (1, 0), FLAG, 2, grace=0)
        self.run_mock.side_effect = fail
        with self.assertRaisesRegex(qa.Failure, "total=1 active=0 exit=2.*stage=input"):
            interruption.verify(exe, self.out, False, self.platform)
        self.assertFalse(self.out.exists())

    def verify(self, exe):
        import interruption
        interruption.verify(exe, self.out, False, self.platform)

    def test_independent_copy_and_only_public_evidence_for_each_platform(self):
        for platform in ("darwin", "win32"):
            self.platform = platform
            self.out = self.base / (platform+".json")
            exe = self.installed()
            self.verify(exe)
            audit = qa.read_object(self.out)
            self.assertIs(audit["passed"], True)
            self.assertIs(audit["tree_empty"], True)
            self.assertEqual(audit["host"]["status"], "interrupted")
            self.assertEqual(audit["host"]["spawn_count"], 1)
            self.assertNotIn("RH_PRIVATE", self.out.read_text(encoding="utf8"))
            self.assertNotIn(str(self.base), self.out.read_text(encoding="utf8"))
        self.assertEqual(self.run_mock.call_count, 2)

    def test_false_positive_and_unexpected_write_rejected(self):
        exe = self.installed()
        changes = [
            {"child_pid": 100}, {"child_pid": True}, {"pid": 106}, {"tool": "unknown"},
            {"start_events": 0}, {"start_events": True}, {"spawn_count": 2}, {"status": "done"},
            {"writes": 1}, {"replay_blocked": 1}, {"input_sha256": "a" * 64}, {"unknown": "RH_PRIVATE"},
        ]
        for change in changes:
            self.change = lambda root, row, process: row.update(change)
            with self.subTest(change=change), self.assertRaises(qa.Failure):
                self.verify(exe)
        for mutation in [
            lambda root, row, p: p.update(tree_empty=False),
            lambda root, row, p: p.update(exit_code=1),
            lambda root, row, p: (root / "worker/A_流水.csv").write_bytes(b"changed"),
            lambda root, row, p: (root / "worker/额外写入.xlsx").write_bytes(b"copy"),
            lambda root, row, p: (root / "extra.json").write_text("{}", encoding="utf8"),
        ]:
            self.change = mutation
            with self.assertRaises(qa.Failure):
                self.verify(exe)
        self.assertFalse(self.out.exists())

    def test_existing_report_or_other_executable_never_starts(self):
        exe = self.installed()
        with self.assertRaises((qa.Failure, OSError)):
            self.verify(exe.with_name("other"))
        self.out.write_text("keep", encoding="utf8")
        with self.assertRaises(qa.Failure):
            self.verify(exe)
        self.assertEqual(self.out.read_text(encoding="utf8"), "keep")
        self.run_mock.assert_not_called()
