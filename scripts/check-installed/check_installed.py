#!/usr/bin/env python3
"""Verify a copy of the installed release using only Python 3.9+ standard library."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import sys
import tempfile
from xml.etree import ElementTree as ET
import zipfile

import supervisor


FILES = {"recon": "荣赫试用-A.xlsx", "weekly": "荣赫试用-C.pptx", "minutes": "荣赫试用-D.docx"}
DATA_DIR = "com.ronghe.enterprise-agent"
SAMPLES = (
    "A_流水.csv", "A_台账.csv", "B_流水.csv", "B_台账.csv", "C_进度表.csv", "C_说明.md",
    "现场照片-1.png", "现场照片-2.png", "D_会议记录.txt", "E1_缺金额列.csv", "E2_混合币种.csv",
    "E3_空单据号.csv", "E4_错误金额精度.csv", "E5_无效日期.csv", "trial-skills/minutes/SKILL.md",
    "trial-skills/recon/SKILL.md", "trial-skills/weekly-v1/SKILL.md", "trial-skills/weekly-v2.zip",
    "trial-skills/needs-adaptation.zip",
)
MAC_RESOURCES = "Contents/Resources/"
DENY_NETWORK = "(version 1)(allow default)(deny network*)"
MISSING = "随包办公运行时缺失或未通过完整性检查"


class Failure(Exception):
    pass


def require(condition, message):
    if not condition:
        raise Failure(message)


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as src:
        for block in iter(lambda: src.read(512 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def hex_text(value, length=64):
    return isinstance(value, str) and len(value) == length and all(c in "0123456789abcdef" for c in value)


def read_object(path):
    def unique(pairs):
        result = dict(pairs)
        require(len(pairs) == len(result), "JSON 字段重复")
        return result

    require(path.stat().st_size <= 2 * 1024 * 1024, "清单或报告过大")
    obj = json.loads(path.read_text(encoding="utf-8-sig"), object_pairs_hook=unique)
    require(isinstance(obj, dict), "清单或报告应为 JSON 对象")
    return obj


def plain(path, directory=False):
    info = path.lstat()
    valid_type = stat.S_ISDIR if directory else stat.S_ISREG
    require(valid_type(info.st_mode) and not (getattr(info, "st_file_attributes", 0) & 0x400),
            "拒绝链接、重解析点或非普通文件")


def checked_file(base, name):
    # Names come exclusively from the fixed lists below, never from a manifest or report.
    plain(base, directory=True)
    parts = name.split("/")
    for part in parts[:-1]:
        base = base / part
        plain(base, directory=True)
    path = base / parts[-1]
    plain(path)
    return path


def layout(platform):
    if platform == "darwin":
        return "Contents/MacOS/enterprise-agent", MAC_RESOURCES + "runtime/", "node"
    require(platform == "win32", "仅支持 macOS 和 Windows")
    return "enterprise-agent.exe", "runtime/", "node.exe"


def assets(platform):
    exe, runtime, node = layout(platform)
    names = [exe, runtime + "manifest.json", runtime + node, runtime + "LICENSE", runtime + "agent-host.mjs"]
    names.extend(runtime + "samples/" + name for name in SAMPLES)
    if platform == "darwin":
        names.extend(("Contents/Info.plist", "Contents/_CodeSignature/CodeResources", MAC_RESOURCES + "icon.icns"))
    return names


def snapshot(base, platform):
    _, runtime, node = layout(platform)
    hashes = {name: digest(checked_file(base, name)) for name in assets(platform)}
    manifest = read_object(base / runtime / "manifest.json")
    required = {name[len(runtime):]: value for name, value in hashes.items()
                if name.startswith(runtime) and name != runtime + "manifest.json"}
    require(manifest.get("version") == 1 and manifest.get("platform") == platform
            and manifest.get("arch") in (("x64", "arm64") if platform == "darwin" else ("x64",))
            and manifest.get("node_sha256") == required[node] and manifest.get("files") == required,
            "随包清单、平台或文件摘要不符")
    return hashes


def verify_windows_install(source, hashes):
    manifest = checked_file(source, "trial-files.json")
    receipt = checked_file(source, "trial-install.json")
    files, install = read_object(manifest), read_object(receipt)
    product = "com.ronghe.enterprise-agent.windows-trial"
    require(files.get("product") == install.get("product") == product and files.get("format") == 1
            and files.get("arch") == "x64" and install.get("manifest") == digest(manifest)
            and os.path.normcase(os.path.normpath(install.get("directory", ""))) == os.path.normcase(str(source)),
            "Windows 安装回执未绑定当前目录或安装清单")
    entries = files.get("files", [])
    listed = {item["name"]: item["sha256"] for item in entries}
    require(len(listed) == len(entries) and all(listed.get(k) == v for k, v in hashes.items()),
            "Windows 安装清单与程序或运行时不符")
    return {"trial-files.json": digest(manifest), "trial-install.json": digest(receipt)}


def workflow_present(examples, required):
    found = [b"```ronghe-workflow" in (examples / name / "SKILL.md").read_bytes()
             for name in ("recon", "weekly-v1", "minutes")]
    require(not any(found) or all(found), "三类技能只有部分包含工作流，请重新核对版本")
    require(not required or all(found), "当前验收要求三类工作流，旧版样例无法通过")
    return all(found)


def skill_binding(path, expected_id):
    text = path.read_bytes()
    require(("id: " + expected_id) in text.decode("utf8").splitlines(), "随包样例技能标识错误")
    skill = "personal-" + hashlib.sha256(("id:" + expected_id).encode()).hexdigest()[:32]
    # A single-entry SKILL.md pack uses the same canonical path and separators as skillpack.rs.
    canonical = b"SKILL.md\x01" + hashlib.sha256(text).hexdigest().encode("ascii") + b"\x02"
    return skill, "sha256:" + hashlib.sha256(canonical).hexdigest()


def stage(source, target, hashes, skip=None):
    target.mkdir()
    for name, before in hashes.items():
        if name == skip:
            continue
        dest = target / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(checked_file(source, name), dest)
        require(digest(dest) == before, "临时副本与原件不符")


def isolated_env(work):
    work.mkdir()
    for part in ("empty", "home", "tmp", "appdata", "local"):
        (work / part).mkdir()
    env = {key: os.environ[key] for key in ("SystemRoot", "WINDIR", "SystemDrive") if key in os.environ}
    env.update(PATH=str(work / "empty"), LANG="zh_CN.UTF-8", HOME=str(work / "home"),
               USERPROFILE=str(work / "home"), APPDATA=str(work / "appdata"),
               LOCALAPPDATA=str(work / "local"), TEMP=str(work / "tmp"), TMP=str(work / "tmp"),
               TMPDIR=str(work / "tmp"))
    return env


def verify_office(path, kind, workflow):
    try:
        with zipfile.ZipFile(path) as z:
            names = set(z.namelist())
            require(len(names) == len(z.infolist()) <= 300 and
                    sum(p.file_size for p in z.infolist()) <= 32 * 1024**2, "成果结构或解压大小异常")
            require({"[Content_Types].xml", "_rels/.rels"} <= names and z.testzip() is None,
                    "成果缺少 OOXML 清单或 CRC 不符")
            texts = {}
            for part in names:
                if part.endswith((".xml", ".rels")):
                    raw = z.read(part)
                    require(b"<!DOCTYPE" not in raw, "成果不允许外部文档类型")
                    texts[part] = " ".join(ET.fromstring(raw).itertext())
            if kind == "recon":
                text = texts.get("xl/worksheets/sheet1.xml", "")
                require("xl/workbook.xml" in names and all(s in text for s in
                        ("净差合计", "SUM(F2:F5)", "-80.00")), "对账工作簿缺少公式或净差")
            elif kind == "weekly":
                slides = {f"ppt/slides/slide{i}.xml" for i in range(1, 7)}
                media = [n for n in names if n.startswith("ppt/media/")]
                require({n for n in names if n.startswith("ppt/slides/slide") and n.endswith(".xml")} == slides
                        and "ppt/presentation.xml" in names and len(media) == 2
                        and all(z.read(n).startswith(b"\x89PNG\r\n\x1a\n") for n in media),
                        "周报应有六页和两份现场图片")
                progress = texts["ppt/slides/slide2.xml"]
                require("74%" in progress and "-5 个百分点" in progress, "周报完成率或偏差不符")
                if workflow:
                    require("现场复核" in texts["ppt/slides/slide5.xml"], "实际周报缺少技能设置的第 5 页标题")
            else:
                text = texts.get("word/document.xml", "")
                require(all(s in text for s in ("门窗到货清单", "小林", "2026-12-29", "庭院铺装样板照片", "待补")),
                        "会议纪要缺少行动项、责任人或截止日期")
    except (zipfile.BadZipFile, ET.ParseError, RuntimeError) as error:
        raise Failure("成果无法通过 ZIP 或 XML 校验") from error


def verify_batch(row):
    batch = row.get("batch")
    count = {"recon": 7, "weekly": 8, "minutes": 5}[row["kind"]]
    require(isinstance(batch, dict) and hex_text(batch.get("digest")) and batch.get("rejected") == ""
            and len(batch.get("actions", [])) == len(batch.get("completed", [])) == count, "技能步骤回执缺失")
    tokens = set()
    for step in batch["completed"]:
        require(isinstance(step, dict) and step.get("label") and hex_text(step.get("receipt")), "步骤未绑定回执")
        tokens.add(step["receipt"])
    require(len(tokens) == count, "步骤回执重复")
    require(batch.get("confirmed") is True and len(batch.get("checklist", [])) == 2,
            "审核清单不完整或未确认")


def verify_negative_cases(report):
    """按合成资料说明逐项复算验收条件，禁止归档原始错误或业务字段。"""
    expected = [
        {"case": "B", "status": "review", "can_finalize": False, "publish_intents": 0,
         "needs_review": True, "net_difference_cents": None, "group_status": "needs_review",
         "flow_rows": [3, 5], "ledger_rows": [3]},
    ]
    for case, column, row in (("E1", "金额", 1), ("E2", "币种", 3), ("E3", "单据号", 2),
                              ("E4", "金额", 2), ("E5", "日期", 2)):
        expected.append({"case": case, "status": "failed", "can_finalize": False,
                         "publish_intents": 0, "column": column, "row": row})
    count, actual = report.get("negative_cases"), report.get("negative_evidence")
    require(type(count) is int and isinstance(actual, list) and count == len(actual) == len(expected),
            "异常样例数量或逐项证据缺失")
    for evidence, reference in zip(actual, expected):
        # Python 原生相等判断把 True、1 和 1.0 视为相同，验收要求 JSON 类型也相同。
        require(json.dumps(evidence, sort_keys=True) == json.dumps(reference, sort_keys=True),
                f"异常样例 {reference['case']} 的状态、来源行、列名或发布记录不符")


def verify_report(proof, platform, arch, workflow=False, bindings=None):
    report = read_object(checked_file(proof, "report.json"))
    rows = report.get("artifacts")
    require(report.get("verified") is True and report.get("os") == platform
            and report.get("architecture") == arch
            and isinstance(rows, list) and len(rows) == len(FILES), "自检平台、状态或样例数量不符")
    verify_negative_cases(report)
    results, receipts = {}, set()
    for row in rows:
        require(isinstance(row, dict), "成果记录无效")
        kind, receipt = row.get("kind"), row.get("receipt")
        require(kind in FILES and kind not in results and row.get("file") == FILES[kind]
                and row.get("verified") is True and row.get("model", "missing") is None,
                "成果种类、文件名、复核状态或模型记录不符")
        skill = row.get("skill_id", "")
        expected = (skill.startswith("personal-") and hex_text(skill[9:], 32)
                    if workflow or kind == "weekly" else skill == "builtin-" + kind)
        skill_digest = row.get("skill_digest", "")
        require(expected and row.get("version") == "1.0.0" and skill_digest.startswith("sha256:")
                and hex_text(skill_digest[7:]), "技能身份、摘要或版本不符")
        if bindings and kind in bindings:
            require((skill, skill_digest) == bindings[kind], "技能回执与随包原始声明不符")
        require(isinstance(receipt, str) and receipt.startswith("receipt-")
                and hex_text(receipt[8:]) and receipt not in receipts, "成果回执缺失或重复")
        receipts.add(receipt)
        path = checked_file(proof, DATA_DIR + "/artifacts/" + FILES[kind])
        require(digest(path) == row.get("sha256"), "成果摘要不符")
        if workflow:
            verify_batch(row)
        verify_office(path, kind, workflow)
        results[kind] = row["sha256"]
    return results


def check_missing(result, temp, platform):
    require(result["exit_code"] == 2 and result["tree_empty"], "缺件后未按预期停止")
    # The Windows GUI subsystem may not attach a stderr handle.
    require(MISSING in result["stderr"] or (platform == "win32" and not result["stderr"]),
            "缺件后未给出运行时错误")
    require(not any(temp.rglob("report.json")), "缺件时意外生成成功报告")


def evidence_dir(source, dest):
    source = source.resolve(strict=True)
    if dest is None:
        base = Path(tempfile.gettempdir()).resolve()
        require(not base.is_relative_to(source), "临时目录不能位于安装包中")
        return Path(tempfile.mkdtemp(prefix="rh-installed-audit-", dir=base))
    target = dest.resolve()
    require(not target.is_relative_to(source) and not dest.is_symlink() and not target.exists(),
            "请指定包外的新证据目录，不会覆盖已有文件")
    target.mkdir(mode=0o700)
    return target


def verify_copy(copy, hashes, skip):
    for name, expected in hashes.items():
        if name == skip:
            require(not os.path.lexists(copy / name), "缺件被意外补齐")
        else:
            require(digest(checked_file(copy, name)) == expected, "自检改动了随包样例或程序")


def restart_receipts(report):
    rows = report["artifacts"]
    require(len(rows) == 3, "重启前的成果数量不符")
    for field, prefix in (("task_id", "check-"), ("request_id", "publish-")):
        ids = [row.get(field) for row in rows]
        require(all(isinstance(v, str) and v.startswith(prefix) and hex_text(v[len(prefix):]) for v in ids)
                and len(set(ids)) == 3, "重启前任务或请求标识缺失、重复或无效")
    require(all(type(row.get("revision")) is int and row["revision"] == 1 for row in rows),
            "重启前任务版本不符")
    return {row["kind"]: {k: row[k] for k in ("task_id", "request_id", "revision", "version",
                                               "skill_id", "skill_digest", "receipt", "sha256")}
            for row in rows}


def restart_snapshot(proof):
    snapshot = {}
    for name in ["report.json", DATA_DIR + "/db/local/default.sqlite3",
                 *(DATA_DIR + "/artifacts/" + name for name in FILES.values())]:
        path = checked_file(proof, name)
        info = path.stat()
        snapshot[name] = (digest(path), info.st_ino, info.st_mtime_ns)
    for folder in (proof, proof / DATA_DIR / "artifacts", proof / DATA_DIR / "db/local"):
        snapshot[folder.name] = sorted(item.name for item in folder.iterdir())
    require(snapshot["artifacts"] == sorted(FILES.values()), "首轮成果额外新增或缺失")
    return snapshot


def check_restart(command, work, env, first, proof):
    before = restart_snapshot(proof)
    require(before["report.json"][0] == first["report_sha256"], "首轮报告摘要已变动")
    report = read_object(proof / "report.json")
    verify_negative_cases(report)
    receipts = restart_receipts(report)
    arg = "--trial-recheck=" + str(first["pid"])
    require(supervisor.is_recheck(arg) and proof == Path(env["TMPDIR"]) / ("Ronghe-Trial-Check-" + str(first["pid"])),
            "重启目录与首次启动不匹配")
    # Preserve the original executable, process sandbox, empty PATH and temporary data root.
    result = supervisor.run(command[:-1] + [arg], work, dict(env, RH_TRIAL_REPORT_SHA256=first["report_sha256"]))
    require(result["exit_code"] == 0 and result["tree_empty"], "重启后未能离线核对原回执")
    require(restart_snapshot(proof) == before, "只读重启后合成库、三份成果或原报告发生变动")
    del result["stderr"]
    return dict(result, original_pid=first["pid"], original_report_sha256=first["report_sha256"],
                synthetic=True, unchanged=True, receipts=receipts)


def check_launch(copy, work, evidence, hashes, case, platform, arch, workflow, bindings, deny, skip=None,
                 require_restart=False):
    exe = layout(platform)[0]
    env = isolated_env(work)
    argv = [str(copy / exe), "--trial-smoke"]
    if deny:
        argv = ["/usr/bin/sandbox-exec", "-p", DENY_NETWORK] + argv
    result = supervisor.run(argv, work, env)
    tmp = Path(env["TMPDIR"])
    require(not any(Path(env["PATH"]).iterdir()), "自检过程中空 PATH 被写入")
    verify_copy(copy, hashes, skip)
    if skip:
        check_missing(result, tmp, platform)
        result["missing"] = skip
        result["explicit_error"] = MISSING in result["stderr"]
    else:
        require(result["exit_code"] == 0 and result["tree_empty"],
                "完整安装自检未通过，退出码 " + str(result["exit_code"]))
        proof = tmp / ("Ronghe-Trial-Check-" + str(result["pid"]))
        require(list(tmp.rglob("report.json")) == [proof / "report.json"], "报告目录与进程不匹配")
        result["artifacts"] = verify_report(proof, "macos" if platform == "darwin" else "windows",
                                            arch, workflow, bindings)
        dest = evidence / case
        dest.mkdir()
        for name in ["report.json", *(DATA_DIR + "/artifacts/" + file for file in FILES.values())]:
            path = dest / name
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(checked_file(proof, name), path)
        archived = verify_report(dest, "macos" if platform == "darwin" else "windows", arch, workflow, bindings)
        require(archived == result["artifacts"], "归档成果内容不符")
        result["report_sha256"] = digest(dest / "report.json")
        if case == "first" and (require_restart or "task_id" in read_object(dest / "report.json")["artifacts"][0]):
            result["restart"] = check_restart(argv, work, env, result, proof)
            require(not any(Path(env["PATH"]).iterdir()), "只读重启写入空 PATH")
            require(list(tmp.rglob("report.json")) == [proof / "report.json"], "重启不应再次生成报告")
            verify_copy(copy, hashes, skip)
    del result["stderr"]  # Never write raw shell output or absolute home paths to the audit.
    return dict(case=case, **result)


def inspect_install(source, evidence, audit, deny, required):
    platform = sys.platform
    _, runtime, node = layout(platform)
    require(not deny or (platform == "darwin" and Path("/usr/bin/sandbox-exec").is_file()),
            "系统未提供进程级禁网，已停止，请在现有隔离测试机上复验")
    tmp = Path(tempfile.gettempdir()).resolve()
    require(not tmp.is_relative_to(source), "临时目录不能位于原包中")
    before = snapshot(source, platform)
    if platform == "win32":
        audit["install_sha256"] = verify_windows_install(source, before)
    manifest = read_object(source / runtime / "manifest.json")
    examples = source / runtime / "samples/trial-skills"
    workflow = workflow_present(examples, required)
    bindings = {"weekly": skill_binding(examples / "weekly-v1/SKILL.md", "site-weekly")}
    if workflow:
        bindings.update(recon=skill_binding(examples / "recon/SKILL.md", "finance-check"),
                        minutes=skill_binding(examples / "minutes/SKILL.md", "minutes-check"))
    arch = {"x64": "x86_64", "arm64": "aarch64"}[manifest["arch"]]
    audit.update(source_sha256=before, workflow_required=workflow, architecture=arch,
                 runtime_version=manifest["node_version"], sample_count=len(SAMPLES))
    with tempfile.TemporaryDirectory(prefix="rhi-", dir=tmp) as folder:
        base = Path(folder)
        suffix = ".app" if platform == "darwin" else ""
        good = base / ("荣赫 试用" + suffix)
        stage(source, good, before)
        for index, case in enumerate(("first", "relaunch", "without-node", "without-host")):
            skip = {"without-node": runtime + node, "without-host": runtime + "agent-host.mjs"}.get(case)
            if skip:
                copy = base / (case + suffix)
                stage(source, copy, before, skip=skip)
            else:
                copy = good
            audit["phase"] = case
            print("安装副本复验", case, flush=True)
            row = check_launch(copy, base / ("w" + str(index)), evidence, before, case,
                               platform, arch, workflow, bindings, deny, skip, require_restart=required)
            if case == "first":
                audit["restart"] = row.pop("restart", None)
            audit["cases"].append(row)
    audit["phase"] = "compare-source"
    require(snapshot(source, platform) == before, "原安装包或合成资料发生变化")
    if platform == "win32":
        require(verify_windows_install(source, before) == audit["install_sha256"], "安装回执或清单发生改变")
    first, second = audit["cases"][:2]
    audit["matching_artifacts"] = {kind: first["artifacts"][kind] == second["artifacts"][kind]
                                   for kind in FILES}
    audit["source_unchanged"] = True
    audit["phase"] = "done"


def main():
    cli = argparse.ArgumentParser(description="验证已构建的 macOS .app 或已安装的 Windows 目录，不修改原件")
    cli.add_argument("source", type=Path)
    cli.add_argument("--out", type=Path, help="新证据目录，默认保留在系统临时目录")
    cli.add_argument("--require-workflow", action="store_true", help="要求三类真实个人技能及其逐步回执")
    cli.add_argument("--deny-network", action="store_true", help="要求使用 macOS 进程级禁网，无法施加则失败")
    options = cli.parse_args()
    plain(options.source, directory=True)
    source = options.source.resolve(strict=True)
    dest = evidence_dir(source, options.out)
    print("证据目录", dest, flush=True)
    audit = {"schema": 1, "started": datetime.now(timezone.utc).isoformat(), "passed": False,
             "platform": sys.platform, "phase": "preflight", "cases": [], "command": "--trial-smoke",
             "requested_workflow": options.require_workflow, "path": "empty-directory", "network_policy": DENY_NETWORK if options.deny_network else None,
             "network_requests": None, "external_network_capture": False, "model_tested": False,
             "restored_user_state": None, "real_clean_machine": None}
    try:
        inspect_install(source, dest, audit, options.deny_network, options.require_workflow)
        audit["passed"] = True
    except Exception as error:
        audit["error"] = str(error) if isinstance(error, Failure) else type(error).__name__
        raise
    finally:
        audit["finished"] = datetime.now(timezone.utc).isoformat()
        with (dest / "audit.json").open("x", encoding="utf8") as out:
            json.dump(audit, out, ensure_ascii=False, indent=2)
            out.write("\n")
    if audit["restart"]:
        print("首次退出后以独立进程复核原合成工作区，三份成果、数据库和原回执均未变动。")
    print("两次独立自检、三种成果、六个异常样例、两项缺件检查和原件复核通过。")


if __name__ == "__main__":
    # CI 将输出重定向到管道，Windows 的默认代码页可能无法表示中文路径。
    for stream in (sys.stdout, sys.stderr):
        if stream is not None and not stream.isatty():
            stream.reconfigure(encoding="utf-8", errors="backslashreplace")
    try:
        main()
    except (OSError, Failure, ValueError, RuntimeError, KeyError, TypeError, AttributeError) as error:
        print("验收未通过", error, file=sys.stderr)
        sys.exit(1)
