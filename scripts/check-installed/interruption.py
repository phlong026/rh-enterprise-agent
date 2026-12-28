#!/usr/bin/env python3
"""用完整安装副本验证办公工具的开始事件、中断、拒绝重放与进程回收。"""
import argparse
import json
import os
from pathlib import Path
import sys
import tempfile

import check_installed as qa
from check_installed import require
import supervisor

ROOT = Path(__file__).resolve().parents[2]
FLAG = "--trial-interruption"
SAMPLE = "A_流水.csv"


def checked_report(tmp, process, platform, arch, expected_hash):
    windows = platform == "win32"
    pid = process["pid"]
    tracker = "windows-job-object" if windows else "macos-process-group"
    require(type(pid) is int and 0 < pid <= 0xffffffff and process["tree_empty"] is True
            and process["exit_code"] == 0 and process["tracker"] == tracker
            and (not windows or (type(process.get("system_console")) is bool
                                 and process.get("processes") == 2 + int(process["system_console"]))),
            "验收进程未正常结束、启动次数不符或仍有进程残留")
    proof = tmp / ("Ronghe-Interrupt-" + str(pid))
    qa.plain(proof, directory=True)
    require(list(tmp.glob("Ronghe-Interrupt-*")) == [proof]
            and {p.name for p in proof.iterdir()} == {"report.json", "worker"},
            "中断工作区数量或内容不符")
    sample = qa.checked_file(proof, "worker/" + SAMPLE)
    require(list(sample.parent.iterdir()) == [sample] and sample.stat().st_nlink == 1
            and qa.digest(sample) == expected_hash, "中断后产生额外文件或原始样例已改变")
    path = qa.checked_file(proof, "report.json")
    require(0 < path.stat().st_size <= 4096 and path.stat().st_nlink == 1, "中断报告超限或存在额外链接")
    row = qa.read_object(path)
    child = row.get("child_pid")
    require(type(child) is int and 0 < child <= 0xffffffff and child != pid, "缺少独立的子进程标识")
    require(not windows or process.get("observed_node") == child, "作业内随包工具与宿主报告不符")
    expected = {"schema": 1, "pid": pid, "child_pid": child, "tool": "inspect_table_header",
                "os": "windows" if windows else "macos", "arch": arch,
                "status": "interrupted", "message": "本机工具执行中断，未重试。",
                "start_events": 1, "spawn_count": 1, "replay_blocked": True, "writes": 0,
                "input_sha256": expected_hash}
    require(json.dumps(row, sort_keys=True) == json.dumps(expected, sort_keys=True),
            "缺少执行中断证据、出现重放或报告带有未知字段")
    return row, qa.digest(path)


def verify(executable, output, deny, platform):
    exe, runtime, _ = qa.layout(platform)
    executable = executable.absolute()
    source = executable.parents[len(Path(exe).parts) - 1]
    require(executable == qa.checked_file(source, exe), "请指定试用版安装目录中的可执行文件")
    source = source.resolve(strict=True)
    dest = output.parent.resolve(strict=True) / output.name
    require(dest.suffix.lower() == ".json" and not dest.is_relative_to(source) and not os.path.lexists(dest),
            "请指定安装目录外的全新 JSON 报告")
    require(not deny or (platform == "darwin" and Path("/usr/bin/sandbox-exec").is_file()),
            "本机无法对该进程施加禁网限制")
    tmp = Path(tempfile.gettempdir()).resolve()
    require(not tmp.is_relative_to(source), "临时目录不能位于原安装内")
    hashes = qa.snapshot(source, platform)
    install = qa.verify_windows_install(source, hashes) if platform == "win32" else None
    sample = hashes[runtime + "samples/" + SAMPLE]
    host = hashes[runtime + "agent-host.mjs"]
    require(sample == qa.digest(qa.checked_file(ROOT, "samples/" + SAMPLE))
            and host == qa.digest(qa.checked_file(ROOT, "packages/agent-host/agent-host.mjs")),
            "安装版办公工具或样例与本次验收版本不符")
    arch = {"x64": "x86_64", "arm64": "aarch64"}[qa.read_object(source / runtime / "manifest.json")["arch"]]
    with tempfile.TemporaryDirectory(prefix="rh-int-", dir=tmp) as folder:
        base = Path(folder)
        copy = base / ("中断 副本.app" if platform == "darwin" else "中断 副本")
        qa.stage(source, copy, hashes)
        work = base / "check"
        env = qa.isolated_env(work)
        argv = [str(copy / exe), FLAG]
        if deny:
            argv = ["/usr/bin/sandbox-exec", "-p", qa.DENY_NETWORK] + argv
        try:
            process = supervisor.run(argv, work, env, timeout=60)
        except supervisor.JobCountError as error:
            # No job output, user paths or arbitrary filenames may enter the CI log.
            stage = "launch"
            proofs = list(Path(env["TMPDIR"]).glob("Ronghe-Interrupt-*"))
            if len(proofs) == 1:
                stage = "workspace"
                if (proofs[0] / "worker" / SAMPLE).is_file():
                    stage = "input"
                if (proofs[0] / "report.json").is_file():
                    stage = "report"
            raise qa.Failure(f"{error} stage={stage}") from error
        require(not any(Path(env["PATH"]).iterdir()), "空程序搜索目录发生写入")
        qa.verify_copy(copy, hashes, None)
        row, fingerprint = checked_report(Path(env["TMPDIR"]), process, platform, arch, sample)
    require(hashes == qa.snapshot(source, platform), "原安装或样例已改变")
    if install:
        require(install == qa.verify_windows_install(source, hashes), "原安装回执已改变")
    result = {"schema": 1, "passed": True, "synthetic": True, "source_unchanged": True,
              "tree_empty": True, "tracker": process["tracker"], "processes": process.get("processes"),
              "observed_node": process.get("observed_node"), "system_console": process.get("system_console"),
              "path": "empty-directory", "network_policy": qa.DENY_NETWORK if deny else None,
              "network_requests": None, "executable_sha256": hashes[exe], "agent_host_sha256": host,
              "report_sha256": fingerprint, "host": row}
    with dest.open("x", encoding="utf8") as stream:
        json.dump(result, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def diagnostic(error):
    if isinstance(error, (qa.Failure, supervisor.JobCountError)):
        return str(error)
    return type(error).__name__


def main():
    cli = argparse.ArgumentParser(description="AC02B 隔离复验安装版办公子进程的执行中断", allow_abbrev=False)
    cli.add_argument("executable", type=Path)
    cli.add_argument("report", type=Path)
    cli.add_argument("--deny-network", action="store_true", help="在 macOS 禁止验收进程联网")
    args = cli.parse_args()
    verify(args.executable, args.report, args.deny_network, sys.platform)
    print("本机工具执行中断，未重试。未写出成果，专用进程组已清空。")


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        if stream is not None and not stream.isatty():
            stream.reconfigure(encoding="utf8", errors="backslashreplace")
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, IndexError, TypeError, AttributeError, qa.Failure) as error:
        print("中断验收未通过", diagnostic(error), file=sys.stderr)
        sys.exit(1)
