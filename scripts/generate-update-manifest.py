"""Generate an incremental delta update manifest + staged files for Victor AI."""

from __future__ import annotations

import hashlib
import json
import shutil
from datetime import datetime, timezone
from pathlib import Path

UPDATABLE_REL_PATHS = [
    "Victor AI.exe",
    "bin/freefall-windows.exe",
    "Victor AI.cmd",
    "Victor AI Brain.cmd",
    "QUICK-START.txt",
    "LICENSE.txt",
]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    return h.hexdigest().upper()


def main() -> None:
    root = Path(__file__).resolve().parent.parent
    dist_dir = root / "dist" / "Victor-AI-Windows-x64"
    if not dist_dir.is_dir():
        raise SystemExit(f"Missing dist directory: {dist_dir}")

    out_root = root / "website" / "updates"
    files_out = out_root / "files"
    if files_out.exists():
        shutil.rmtree(files_out)
    files_out.mkdir(parents=True, exist_ok=True)

    entries = []
    for rel in UPDATABLE_REL_PATHS:
        src = dist_dir / rel
        if not src.is_file():
            continue
        dst = files_out / rel
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dst)
        entries.append(
            {
                "path": rel.replace("\\", "/"),
                "size": src.stat().st_size,
                "sha256": sha256_file(src),
            }
        )

    manifest = {
        "version": "0.3.0",
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "files": entries,
    }
    manifest_path = out_root / "manifest.json"
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(f"Wrote {manifest_path} ({len(entries)} files)")


if __name__ == "__main__":
    main()
