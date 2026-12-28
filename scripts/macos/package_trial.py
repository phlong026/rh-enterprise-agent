#!/usr/bin/env python3
"""Build or verify this project's Apple Silicon trial image without launching the app."""
import argparse
from contextlib import contextmanager
import json
import os
from pathlib import Path
import plistlib
import subprocess
import sys
import tempfile
import unicodedata

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "check-installed"))
from check_installed import Failure, assets, digest, plain, read_object, require, snapshot

APP = "荣赫企业Agent.app"
DMG = "Ronghe-Trial-macos-arm64.dmg"
README_NAME = "请先阅读.txt"
README = """荣赫企业 Agent · Apple 芯片 Mac 内部试用版

1. 请先核对可信渠道提供的 SHA-256。此应用使用临时签名，未获 Developer ID 分发签名和 Apple 公证。
   如系统或公司策略阻止启动，请暂停并交给管理员审核。请勿关闭系统保护。
2. 退出旧版。已有本机工作区时先完整备份，首次打开可能升级数据库。
3. 将“荣赫企业Agent”拖到 Applications，或复制到自己新建的试用目录。已有同名应用时请保留旧版，勿覆盖。
4. 推出磁盘映像，从复制后的应用打开。先用合成样例试做收款对账、项目周报或会议纪要。
5. 包中已含办公运行时。基础流程可离线使用，模型服务、模型权重和企业账号需另行准备。

卸载时退出应用并移除试用副本，保留工作目录和另存的业务成果。切换旧版前请核对数据库版本。
"""
HDI = "/usr/bin/hdiutil"


def run(*args):
    proc = subprocess.run(args, stdin=subprocess.DEVNULL, capture_output=True, timeout=300,
                          env={**os.environ, "LC_ALL": "C"})
    if proc.returncode:
        raise Failure(f"{Path(args[0]).name} 失败 {proc.returncode} " +
                      proc.stderr.decode("utf-8", "replace")[-600:])
    return (proc.stdout + proc.stderr).decode("utf-8", "replace")


def destination(path):
    require(not path.is_symlink(), "目标目录不能是符号链接")
    folder = path.resolve()
    require(all(p.casefold() != "applications" and not p.casefold().endswith(".app")
                for p in folder.parts), "请使用应用和 Applications 以外的工作目录")
    return folder


def unused(path):
    if os.path.lexists(path):
        raise FileExistsError("保留现有文件或目录，请另选位置 " + str(path))


def separate(output, install):
    # Compare resolved paths even when one side does not exist on a case-insensitive Mac.
    out, dest = (Path(unicodedata.normalize("NFD", str(p)).casefold()) for p in (output, install))
    require(not out.is_relative_to(dest) and not dest.is_relative_to(out),
            "试装目录和镜像目录不得相同或互相包含")


def only_assets(app, names):
    """Reject unexpected files, symlinks and extra directories before copying."""
    plain(app, directory=True)
    files = {app / name for name in names}
    folders = {d for f in files for d in f.parents if app in d.parents}
    for path in app.rglob("*"):
        require(path in files or path in folders, "发现清单以外的内容")
        plain(path, directory=path in folders)


def inspect_app(app):
    require(app.name == APP, "应用名称不符")
    only_assets(app, assets("darwin"))
    hashes = snapshot(app, "darwin")
    with (app / "Contents/Info.plist").open("rb") as stream:
        info = plistlib.load(stream)
    require(info.get("CFBundleIdentifier") == "com.ronghe.enterprise-agent"
            and info.get("CFBundleExecutable") == "enterprise-agent", "应用标识不符")
    runtime = app / "Contents/Resources/runtime"
    manifest = read_object(runtime / "manifest.json")
    require(manifest.get("arch") == "arm64", "运行时清单架构不符")
    for binary in (app / "Contents/MacOS/enterprise-agent", runtime / "node"):
        require(os.access(binary, os.X_OK) and run("/usr/bin/lipo", "-archs", binary).strip() == "arm64",
                "主程序与内置 Node 必须均为 arm64 可执行文件")
    run("/usr/bin/codesign", "--verify", "--deep", "--strict", app)
    run("/usr/bin/codesign", "--verify", "--strict", runtime / "node")
    require("Signature=adhoc" in run("/usr/bin/codesign", "-dv", app).splitlines(),
            "此流程仅适用于临时签名的内部试用版")
    return {"version": info["CFBundleShortVersionString"], "arch": "arm64", "signature": "adhoc",
            "node_version": manifest["node_version"], "node_sha256": manifest["node_sha256"],
            "files": hashes}


def readonly(folder):
    return bool(os.statvfs(folder).f_flag & os.ST_RDONLY)


@contextmanager
def mounted(image, parent):
    mount = Path(tempfile.mkdtemp(prefix=".rh-mount-", dir=parent))
    try:
        run(HDI, "attach", "-readonly", "-nobrowse", "-noautoopen", "-mountpoint", mount, image)
        require(os.path.ismount(mount) and readonly(mount), "本次专用目录没有只读挂载")
        yield mount
    finally:
        # Never eject by volume name, and never recursively remove a mount point.
        if os.path.ismount(mount):
            run(HDI, "detach", mount)
        if mount.exists():
            mount.rmdir()


def verify(image, install, expected=None):
    unused(install)
    install = destination(install)
    plain(image)
    image = image.resolve()
    separate(image.parent, install)
    checksum = image.with_name(image.name + ".sha256")
    plain(checksum)
    sha = digest(image)
    require(checksum.stat().st_size <= 1024
            and checksum.read_bytes() == f"{sha}  {image.name}\n".encode(), "镜像摘要或文件名不符")
    run(HDI, "verify", image)
    install.parent.mkdir(parents=True, exist_ok=True)
    with mounted(image, install.parent) as volume:
        require({p.name for p in volume.iterdir()} == {APP, "Applications", README_NAME},
                "镜像根目录只能包含应用、安装链接和试用说明")
        link = volume / "Applications"
        require(link.is_symlink() and os.readlink(link) == "/Applications", "安装链接不符")
        readme = volume / README_NAME
        plain(readme)
        require(readme.read_bytes() == README.encode(), "安装说明不符")
        result = inspect_app(volume / APP)
        require(expected is None or expected == result, "镜像中的应用与输入不一致")
        install.mkdir(mode=0o700)
        run("/usr/bin/ditto", volume / APP, install / APP)
    require(inspect_app(install / APP) == result, "试装副本校验失败")
    return {**result, "image": image.name, "sha256": sha, "readonly": True,
            "detached": True, "installed_copy_verified": True}


def publish(work, output, names):
    created = []
    try:
        for name in names:
            source, target = work / name, output / name
            original = source.lstat()
            os.link(source, target)
            created.append((target, original))
    except BaseException:
        failed = []
        for target, original in reversed(created):
            try:
                current = target.lstat()
                if (os.path.samestat(original, current) and original.st_size == current.st_size
                        and original.st_mtime_ns == current.st_mtime_ns):
                    target.unlink()
            except FileNotFoundError:
                continue
            except OSError:
                failed.append(target.name)
        if failed:
            raise Failure("交付中断，以下文件未能回滚，请手动核对 " + "、".join(failed))
        raise


def build(app, output, install):
    output = destination(output)
    names = (DMG, DMG + ".sha256", DMG + ".json")
    for name in names:
        unused(output / name)
    unused(install)
    install = destination(install)
    separate(output, install)
    expected = inspect_app(app)
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".rh-build-", dir=output) as work:
        stage = Path(work) / "source"
        stage.mkdir()
        run("/usr/bin/ditto", app, stage / APP)
        (stage / "Applications").symlink_to("/Applications", target_is_directory=True)
        (stage / README_NAME).write_text(README, encoding="utf-8")
        image = Path(work) / DMG
        run(HDI, "create", "-format", "UDZO", "-fs", "HFS+", "-volname", "荣赫企业Agent 试用版",
            "-srcfolder", stage, image)
        (Path(work) / names[1]).write_text(f"{digest(image)}  {DMG}\n", encoding="ascii")
        result = verify(image, install, expected)
        (Path(work) / names[2]).write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n",
                                            encoding="utf-8")
        publish(Path(work), output, names)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    pack = commands.add_parser("build")
    pack.add_argument("--app", required=True, type=Path)
    pack.add_argument("--output", required=True, type=Path)
    check = commands.add_parser("verify")
    check.add_argument("--dmg", required=True, type=Path)
    for command in (pack, check):
        command.add_argument("--install-dir", required=True, type=Path)
    args = parser.parse_args()
    result = (build(args.app.absolute(), args.output, args.install_dir) if args.command == "build"
              else verify(args.dmg, args.install_dir))
    print(json.dumps(result, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (Failure, OSError, subprocess.TimeoutExpired, ValueError, plistlib.InvalidFileException) as exc:
        sys.exit("Mac 试用包核验未通过。" + str(exc))
