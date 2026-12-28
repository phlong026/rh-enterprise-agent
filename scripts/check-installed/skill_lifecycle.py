#!/usr/bin/env python3
"""核对安装副本中个人技能的导入、重开、升级和确认回退。仅使用 Python 3.9+ 标准库。"""
import argparse
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import stat
import sys
import tempfile
import zipfile

import check_installed as qa
from check_installed import require
import supervisor


def deny_supported():
    return sys.platform == "darwin" and Path("/usr/bin/sandbox-exec").is_file()


def bounded(base, name, maximum):
    path = qa.checked_file(base, name)
    info = path.stat()
    require(0 < info.st_size <= maximum and info.st_nlink == 1, "文件超限、为空或存在额外链接")
    return path


def bindings(samples):
    """从固定随包样例独立计算包摘要。不解压到目录，不使用报告提供的文件名。"""
    key, first = qa.skill_binding(bounded(samples, "weekly-v1/SKILL.md", 65536), "site-weekly")
    archive = bounded(samples, "weekly-v2.zip", 65536)
    fixed = ("SKILL.md", "references/readme.md", "templates/review.txt")
    canonical = bytearray()
    with zipfile.ZipFile(archive) as bundle:
        require(sorted(bundle.namelist()) == ["weekly-v2/" + name for name in fixed],
                "升级包文件名称、数量或目录不符")
        for name in fixed:
            entry = bundle.getinfo("weekly-v2/" + name)
            require(not stat.S_ISLNK(entry.external_attr >> 16) and 0 < entry.file_size <= 65536,
                    "只允许随包的三个小型文本文件")
            contents = bundle.read(entry)
            require(len(contents) == entry.file_size, "升级包正文不完整")
            canonical.extend(name.encode() + b"\x01" + hashlib.sha256(contents).hexdigest().encode() + b"\x02")
    second = "sha256:" + hashlib.sha256(canonical).hexdigest()
    return {"id": key,
            "v1": {"version": "1.0.0", "digest": first, "steps": 5, "lag_pp": 3, "slide5": "现场复核"},
            "v2": {"version": "2.0.0", "digest": second, "steps": 5, "lag_pp": 5, "slide5": "纠偏安排"},
            "restricted_sha256": qa.digest(bounded(samples, "needs-adaptation.zip", 65536))}


def check_catalog(proof, report, info, samples, states):
    db = bounded(proof, qa.DATA_DIR + "/db/local/default.sqlite3", 2 * 1024 * 1024)
    require(qa.digest(db) == report["db_sha256"] and set(db.parent.iterdir()) == {db},
            "合成技能库摘要不符或仍有未落盘的日志")
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro&immutable=1", uri=True)) as conn:
        conn.execute("PRAGMA trusted_schema=OFF")
        conn.execute("PRAGMA query_only=ON")
        saved = conn.execute("SELECT value FROM meta WHERE key='trial.skills.v1' AND length(value)<=65536").fetchone()
    require(saved is not None, "未找到技能目录")
    rows = [r for r in json.loads(saved[0]) if r["source"] == "personal"]
    require(len(rows) == len(states), "个人技能重复写入或丢失")
    directory = qa.DATA_DIR + "/skills/personal/" + info["id"]
    installed = set()
    for slot, version, state in states:
        expected = info[version]
        matches = [row for row in rows if row["version"] == expected["version"]]
        require(len(matches) == 1, "技能版本不唯一")
        row = matches[0]
        receipt = row["receipt"]
        token = row["activation_id"]
        require(row["skill_id"] == receipt["skill_id"] == info["id"]
                and row["state"] == state and row["pinned"] is True and row.get("pending") is None
                and row["digest"] == receipt["digest"] == expected["digest"]
                and row["version"] == receipt["version"] and receipt["request_id"] == token
                and token.startswith("act-") and qa.hex_text(token[4:]) and receipt["loaded_at"] > 0
                and receipt["executor"] == "ronghe-office-rust" and receipt["policy"] == "office-data-only-v1"
                and hashlib.sha256(token.encode()).hexdigest() == report[slot]["activation_sha256"],
                "固定状态、装载回执、版本或摘要不符")
        name = expected["digest"][7:] + (".md" if version == "v1" else ".zip")
        data = bounded(proof, directory + "/" + name, 65536)
        original = qa.checked_file(samples, "weekly-v1/SKILL.md" if version == "v1" else "weekly-v2.zip")
        require(qa.digest(data) == qa.digest(original), "已安装技能与随包原件不符")
        installed.add(data)
    require(set((proof / directory).iterdir()) == installed, "发现重复或额外技能文件")


def checked_report(proof, pid, system, arch, info, samples, previous=None):
    name = "recheck.json" if previous else "report.json"
    path = bounded(proof, name, 16 * 1024)
    report = qa.read_object(path)

    def version(slot, kind):
        activation = report.get(slot, {}).get("activation_sha256")
        require(qa.hex_text(activation), "缺少有效装载回执摘要")
        return dict(info[kind], activation_sha256=activation)

    expected = {"schema": 1, "phase": "recheck" if previous else "install",
                "pid": pid, "os": system, "architecture": arch, "skill_id": info["id"],
                "db_sha256": report.get("db_sha256"), "pinned": True, "name_conflict": True}
    if previous:
        first, digest = previous
        expected.update(first_pid=first["pid"], first_sha256=digest, restored=first["active"],
                        upgraded=version("upgraded", "v2"), rollback=version("rollback", "v1"),
                        old_version_resolved=True, rollback_guard=True, adaptation_required=True,
                        placeholder_license_rejected=True,
                        matched_version="2.0.0", personal_versions=2, restricted_sha256=info["restricted_sha256"])
        require(len({expected[k]["activation_sha256"] for k in ("restored", "upgraded", "rollback")}) == 3,
                "重开、升级、回退的装载回执不得混用")
        states = (("rollback", "v1", "active"), ("upgraded", "v2", "standby"))
    else:
        expected.update(active=version("active", "v1"), personal_versions=1,
                        pre_activation_blocked=True, duplicate_reused=True)
        states = (("active", "v1", "active"),)
    # 逐字段核对 JSON 类型，拒绝布尔值被替换为 1 或在报告里夹带其它原文。
    require(json.dumps(report, sort_keys=True) == json.dumps(expected, sort_keys=True), "技能报告字段或取值不符")
    check_catalog(proof, report, info, samples, states)
    return report, qa.digest(path)


def verify(executable, output, deny, platform):
    exe, runtime, _ = qa.layout(platform)
    executable = executable.absolute()
    source = executable.parents[len(Path(exe).parts) - 1]
    require(executable == qa.checked_file(source, exe), "请指定已安装的荣赫试用版可执行文件")
    source = source.resolve(strict=True)
    dest = output.parent.resolve(strict=True) / output.name
    require(dest.suffix.lower() == ".json" and not dest.is_relative_to(source) and not os.path.lexists(dest),
            "报告需为安装目录外、尚不存在的 JSON 文件")
    require(not deny or (platform == "darwin" and deny_supported()), "当前设备不支持进程级禁网")
    tmp = Path(tempfile.gettempdir()).resolve()
    require(not tmp.is_relative_to(source), "临时目录不能位于原安装中")
    before = qa.snapshot(source, platform)
    arch = {"x64": "x86_64", "arm64": "aarch64"}[qa.read_object(source / runtime / "manifest.json")["arch"]]
    system = "macos" if platform == "darwin" else "windows"
    with tempfile.TemporaryDirectory(prefix="rhs-", dir=tmp) as folder:
        base = Path(folder)
        copy = base / ("试用技能.app" if platform == "darwin" else "试用技能")
        qa.stage(source, copy, before)
        samples = copy / runtime / "samples/trial-skills"
        info = bindings(samples)
        work = base / "run"
        env = qa.isolated_env(work)
        prefix = ["/usr/bin/sandbox-exec", "-p", qa.DENY_NETWORK] if deny else []

        def launch(flag, **extra):
            result = supervisor.run(prefix + [str(copy / exe), flag], work, dict(env, **extra))
            pid = result["pid"]
            require(type(pid) is int and 0 < pid <= 0xffffffff and result["tree_empty"] is True
                    and result["exit_code"] == 0 and not any(Path(env["PATH"]).iterdir())
                    and (platform != "win32" or result.get("processes") == 1),
                    "技能复验进程异常、存在残留进程或空 PATH 被写入")
            qa.verify_copy(copy, before, None)
            return pid

        first_pid = launch("--trial-skill-check")
        proof = Path(env["TMPDIR"]) / ("Ronghe-Skill-Check-" + str(first_pid))
        first, digest = checked_report(proof, first_pid, system, arch, info, samples)
        second_pid = launch("--trial-skill-recheck=" + str(first_pid), RH_TRIAL_SKILL_SHA256=digest)
        require(second_pid != first_pid and qa.digest(bounded(proof, "report.json", 16 * 1024)) == digest,
                "两次启动进程相同或初始报告发生变化")
        recheck, final_hash = checked_report(proof, second_pid, system, arch, info, samples, (first, digest))
    require(qa.snapshot(source, platform) == before, "原安装文件或样例发生变化")
    audit = {"schema": 1, "passed": True, "synthetic": True, "executable_sha256": before[exe],
             "network_policy": qa.DENY_NETWORK if deny else None, "network_requests": None,
             "source_unchanged": True, "path": "empty-directory", "first": first, "recheck": recheck,
             "first_sha256": digest, "recheck_sha256": final_hash}
    with dest.open("x", encoding="utf8") as stream:
        json.dump(audit, stream, ensure_ascii=False, indent=2)
        stream.write("\n")


def main():
    parser = argparse.ArgumentParser(description="验证荣赫试用版安装副本中的技能重开、升级与回退")
    parser.add_argument("executable", type=Path)
    parser.add_argument("report", type=Path, help="新的 JSON 报告")
    parser.add_argument("--deny-network", action="store_true", help="在 macOS 上禁止两个进程联网")
    options = parser.parse_args()
    verify(options.executable, options.report, options.deny_network, sys.platform)
    print("技能跨进程复验通过。首次固定与回执已恢复，升级、回退确认和缺少依赖拦截均生效。")


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        if stream is not None and not stream.isatty():
            stream.reconfigure(encoding="utf-8", errors="backslashreplace")
    try:
        main()
    except (OSError, ValueError, RuntimeError, KeyError, IndexError, TypeError, AttributeError,
            qa.Failure, sqlite3.Error, zipfile.BadZipFile) as error:
        print("技能验收未通过", error if isinstance(error, qa.Failure) else type(error).__name__, file=sys.stderr)
        sys.exit(1)
