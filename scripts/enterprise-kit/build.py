"""只用 Python 标准库组装独立试用配套包。最终运行不需要 Python。"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import zipfile

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
NAME = "Ronghe-Enterprise-Kit.zip"
PRODUCT = "rh-enterprise-kit-v1"
SERVICE = "services/enterprise-server/"
FILES = {
    "LICENSE": REPO / "LICENSE",
    "README.md": REPO / "docs" / "trial" / "enterprise-kit.md",
    "Start.cmd": HERE / "Start.cmd",
    "Start.command": HERE / "Start.command",
}
for part in ("access", "admin", "app", "billing", "contract", "crypto", "database", "postgres", "signing", "upstream"):
    rel = SERVICE + "src/" + part + ".mjs"
    FILES[rel] = REPO / rel
for part in ("trial-v1.sql", "trial-v2.sql", "trial-v3.sql", "trial-v4.sql"):
    rel = SERVICE + "deploy/" + part
    FILES[rel] = REPO / rel
for part in ("index.html", "style.css", "app.js"):
    rel = "apps/admin-web/" + part
    FILES[rel] = REPO / rel


def digest(data):
    return hashlib.sha256(data).hexdigest()


def payload():
    result = {}
    for name, source in FILES.items():
        if not source.is_file() or source.is_symlink() or source.resolve() != source:
            raise ValueError("组件必须为固定的普通文件 " + name)
        data = source.read_bytes()
        if name == "Start.cmd":
            data = data.replace(b"\r\n", b"\n").replace(b"\n", b"\r\n")
        else:
            data = data.replace(b"\r\n", b"\n")
        result[name] = data
    manifest = {"product": PRODUCT, "files": {name: digest(data) for name, data in result.items()}}
    manifest_bytes = (json.dumps(manifest, sort_keys=True, indent=2) + "\n").encode()
    result["kit-files.json"] = manifest_bytes
    entry = HERE / "start.mjs"
    if not entry.is_file() or entry.resolve() != entry:
        raise ValueError("启动文件不能为符号链接")
    program = entry.read_text(encoding="utf-8")
    if program.count("KIT_MANIFEST_SHA256") != 1:
        raise ValueError("启动器校验位缺失")
    result["start.mjs"] = program.replace("KIT_MANIFEST_SHA256", digest(manifest_bytes)).encode()
    return result


def build(folder):
    folder.mkdir(parents=True, exist_ok=True)
    path = folder / NAME
    checksum = folder / (NAME + ".sha256")
    if path.exists() or checksum.exists():
        raise FileExistsError("已有试用包或验收摘要，请指定新的输出目录")
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", compression=zipfile.ZIP_DEFLATED) as output:
        for name, data in sorted(payload().items()):
            info = zipfile.ZipInfo(name, (2026, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = (0o100755 if name == "Start.command" else 0o100644) << 16
            output.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED)
    content = buffer.getvalue()
    with path.open("xb") as file:
        file.write(content)
    with checksum.open("x", encoding="ascii", newline="\n") as file:
        file.write(digest(content) + "  " + NAME + "\n")
    print("Created", path)


def unpack_test(path, folder):
    """验收先比对本次仓库构建的实际文件，绝不运行来自任意路径或未核对的 ZIP 项。"""
    expected = payload()
    with zipfile.ZipFile(path) as archive:
        if sorted(archive.namelist()) != sorted(expected):
            raise ValueError("试用包文件白名单不一致")
        for name, data in expected.items():
            info = archive.getinfo(name)
            if info.file_size != len(data) or archive.read(info) != data:
                raise ValueError("试用包文件和当前构建不一致 " + name)
        folder.mkdir()
        for name, data in expected.items():
            target = folder / name
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as file:
                file.write(archive.read(name))
            if name == "Start.command":
                target.chmod(0o755)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--output", type=Path)
    group.add_argument("--unpack-test", nargs=2, type=Path)
    args = parser.parse_args()
    if args.output:
        build(args.output)
    else:
        unpack_test(*args.unpack_test)
