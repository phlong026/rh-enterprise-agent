#!/usr/bin/env python3
"""独立校验由荣赫企业 Agent 导出的真实 OOXML 文件（.xlsx / .pptx / .docx）。"""
import sys
import zipfile
import xml.etree.ElementTree as ET
from pathlib import Path

import openpyxl


def check_zip_xmls(path: Path) -> list[str]:
    with zipfile.ZipFile(path, "r") as zf:
        bad = zf.testzip()
        if bad is not None:
            raise ValueError(f"{path.name}: ZIP CRC 损坏 -> {bad}")
        names = zf.namelist()
        if "[Content_Types].xml" not in names or "_rels/.rels" not in names:
            raise ValueError(f"{path.name}: 缺少 ECMA-376 必备清单文件")
        for name in names:
            if name.endswith(".xml") or name.endswith(".rels"):
                ET.fromstring(zf.read(name))
        return names


def main() -> None:
    if len(sys.argv) < 2:
        print("用法: verify-ooxml.py <artifacts_dir>", file=sys.stderr)
        sys.exit(2)
    root = Path(sys.argv[1])
    files = sorted(p for p in root.iterdir() if p.suffix in {".xlsx", ".pptx", ".docx"})
    if not files:
        print(f"未在 {root} 找到任何 OOXML 文件", file=sys.stderr)
        sys.exit(1)

    for p in files:
        names = check_zip_xmls(p)
        if p.suffix == ".xlsx":
            wb = openpyxl.load_workbook(p, data_only=False)
            wb_val = openpyxl.load_workbook(p, data_only=True)
            ws = wb[wb.sheetnames[0]]
            ws_val = wb_val[wb_val.sheetnames[0]]
            print(
                f"[OK XLSX] {p.name} | sheets={wb.sheetnames} | rows={ws.max_row} | "
                f"last_F_formula={ws.cell(ws.max_row, 6).value!r} | "
                f"last_F_cached={ws_val.cell(ws_val.max_row, 6).value!r}"
            )
        elif p.suffix == ".pptx":
            slides = sorted(n for n in names if n.startswith("ppt/slides/slide") and n.endswith(".xml"))
            media = sorted(n for n in names if n.startswith("ppt/media/"))
            if len(slides) != 6:
                raise ValueError(f"{p.name}: 期望 6 页幻灯片，实际 {len(slides)} 页")
            print(f"[OK PPTX] {p.name} | slides={len(slides)} | media={len(media)} | xml_parts={len(names)}")
        elif p.suffix == ".docx":
            if "word/document.xml" not in names:
                raise ValueError(f"{p.name}: 缺少 word/document.xml")
            print(f"[OK DOCX] {p.name} | xml_parts={len(names)}")


if __name__ == "__main__":
    main()
