"""Assemble et vérifie les distributions locales de Filiroh, sans données personnelles."""
from collections import defaultdict
from hashlib import sha256
import json
from pathlib import Path
import shutil
import subprocess
import tomllib
from zipfile import ZipFile, ZIP_DEFLATED

ROOT = Path(__file__).resolve().parent
TARGET = "x86_64-pc-windows-msvc"
DIST = ROOT / "dist"
VERSION = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8-sig"))["package"]["version"]
APP = DIST / f"Filiroh-{VERSION}"
BIN = APP / "Filiroh.exe"


def notices():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--offline", "--locked", "--format-version", "1",
         "--filter-platform", TARGET], cwd=ROOT))
    inventory = ["Filiroh | Composants tiers", "",
                 "Les composants sont utilisés dans les versions indiquées ci-dessous.",
                 "Les liens donnent accès aux sources des paquets publiés sans modification.",
                 "Les textes identiques sont regroupés.", ""]
    texts = defaultdict(list)
    for pkg in sorted(metadata["packages"], key=lambda p: p["name"].lower()):
        if not pkg["source"]:
            continue
        name, version = pkg["name"], pkg["version"]
        package = f"{name} {version}"
        inventory.append(f"{package} | {pkg['license']} | https://crates.io/crates/{name}/{version}")
        base = Path(pkg["manifest_path"]).parent
        for file in sorted(base.iterdir()):
            if file.is_file() and file.name.lower().startswith(("license", "licence", "copyright", "notice", "copying", "unlicense")):
                content = file.read_text(encoding="utf-8-sig", errors="replace").strip()
                if content:
                    texts[content].append(package + " / " + file.name)
    for body, owners in texts.items():
        inventory.extend(["", "=" * 72, *owners, "", body])
    path = APP / "Composants.txt"
    path.write_text("\n".join(inventory) + "\n", encoding="utf-8-sig")
    return path


def archive(name, base, paths):
    out = DIST / name
    with ZipFile(out, "w", compression=ZIP_DEFLATED, compresslevel=8) as z:
        for path in sorted(paths):
            z.write(path, path.relative_to(base).as_posix())
    with ZipFile(out) as z:
        if z.testzip() is not None:
            raise RuntimeError(f"Archive endommagée {out}")
        for path in paths:
            if z.read(path.relative_to(base).as_posix()) != path.read_bytes():
                raise RuntimeError(f"Relecture incorrecte {path}")
    return out


if __name__ == "__main__":
    subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "filiroh"],
                   cwd=ROOT, check=True)
    APP.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(ROOT / "target" / TARGET / "release" / "filiroh.exe", BIN)
    guide = APP / "Mode d'emploi.txt"
    shutil.copyfile(ROOT / "Mode d'emploi.txt", guide)
    portable = archive("Filiroh-Windows-x64.zip", DIST, [BIN, guide, notices()])
    sources = [ROOT / f for f in [".cargo/config.toml", ".gitignore", "Cargo.toml",
               "Cargo.lock", "build.rs", "Livrer.py", "README.md", "PERFORMANCES.md", "Mode d'emploi.txt",
               "mesures/0.6.2/direct-iroh.csv", "mesures/0.6.2/relais-iroh.csv",
               "mesures/0.6.2/latence-quic.csv", "examples/mesurer.rs", "examples/fichiers.rs", "examples/rendu.cjs",
               "assets/filiroh.ico", "assets/filiroh.svg", "ui/index.html", "ui/app.js", "ui/style.css",
               "ui/themes.css", "ui/themes.js"]]
    sources += list((ROOT / "src").rglob("*.rs"))
    sources += list((ROOT / "tests").rglob("*.rs"))
    code = archive("Filiroh-sources.zip", ROOT, sources)
    manifest = "".join(f"{sha256(p.read_bytes()).hexdigest()}  {p.relative_to(DIST).as_posix()}\n"
                       for p in (BIN, portable, code))
    (DIST / "SHA256.txt").write_text(manifest, encoding="ascii")
    print(manifest)
