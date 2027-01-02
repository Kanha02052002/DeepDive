"""Zips a folder, with the folder itself inside: python zip.py FOLDER FILE.zip"""
import sys, zipfile
from pathlib import Path

folder, out = Path(sys.argv[1]), sys.argv[2]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for f in sorted(p for p in folder.rglob("*") if p.is_file()):
        z.write(f, f.relative_to(folder.parent), zipfile.ZIP_STORED if f.suffix == ".gguf" else zipfile.ZIP_DEFLATED)
