"""Assemble et vérifie les distributions locales de Filiroh, sans données personnelles."""
from collections import defaultdict
from hashlib import sha256
import json
import os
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


def notices(target=TARGET, destination=APP / "Composants.txt"):
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--offline", "--locked", "--format-version", "1",
         "--filter-platform", target], cwd=ROOT))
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
    if target.endswith("android"):
        inventory.extend(["", "Composants JVM",
                          "org.rustls:rustls-platform-verifier:0.2.0 | MIT OR Apache-2.0",
                          "org.jetbrains.kotlin:kotlin-stdlib:2.2.21 | Apache-2.0",
                          "org.jetbrains:annotations:13.0 | Apache-2.0"])
    destination.write_text("\n".join(inventory) + "\n", encoding="utf-8-sig")
    return destination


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


def source_files():
    sources = [ROOT / f for f in [".cargo/config.toml", ".gitignore", "Cargo.toml",
               "Cargo.lock", "build.rs", "Livrer.py", "SignerMisesAJour.cjs", "Filiroh-Portable.cmd", "README.md", "PERFORMANCES.md", "Mode d'emploi.txt",
               "mesures/0.6.6/dossiers.csv", "mesures/0.6.6/historique.csv",
               "mesures/0.6.6/rendu.json", "mesures/0.6.6/rendu-android.json",
               "mesures/0.6.3/dossiers.csv", "mesures/0.6.3/historique.csv",
               "mesures/0.6.3/rendu.json", "mesures/0.6.3/rendu-android.json",
               "mesures/0.6.2/direct-iroh.csv", "mesures/0.6.2/relais-iroh.csv",
               "mesures/0.6.2/latence-quic.csv", "examples/mesurer.rs", "examples/fichiers.rs", "examples/rendu.cjs",
               "examples/maj.cjs", "assets/filiroh.ico", "assets/filiroh.svg", "ui/index.html", "ui/app.js", "ui/style.css",
               "ui/themes.css", "ui/themes.js"]]
    sources += list((ROOT / "src").rglob("*.rs"))
    sources += list((ROOT / "tests").rglob("*.rs"))
    sources.append(ROOT / "examples/interop_android.rs")
    android = ROOT / "android"
    sources.extend(android / name for name in [
        "README.md", "rust.ps1", "settings.gradle", "build.gradle", "gradle.properties",
        "gradlew", "gradlew.bat", "gradle/wrapper/gradle-wrapper.jar",
        "gradle/wrapper/gradle-wrapper.properties", "app/build.gradle",
        "app/src/main/AndroidManifest.xml", "app/src/main/res/drawable/filiroh.xml",
        "app/src/main/res/values/strings.xml", "app/src/main/res/xml/exclusions.xml", "app/src/main/res/xml/no_backup.xml"
    ])
    for tree in ("main", "androidTest"):
        sources.extend((android / "app/src" / tree / "java").rglob("*.java"))
    return sources


def deliver_android():
    """Copie la variante locale déjà construite et contrôle ses ressources."""
    built = ROOT / "android/app/build/outputs/apk/local/app-local.apk"
    metadata = json.loads(built.with_name("output-metadata.json").read_text(encoding="utf-8"))
    if metadata["elements"][0]["versionName"] != VERSION:
        raise RuntimeError("Les versions Android et Rust diffèrent.")
    with ZipFile(built) as apk:
        if apk.testzip() is not None:
            raise RuntimeError("APK endommagé")
        for abi in ("arm64-v8a", "x86_64"):
            if not apk.read(f"lib/{abi}/libfiliroh.so").startswith(b"\x7fELF"):
                raise RuntimeError(f"Moteur absent pour {abi}")
        for path in (ROOT / "ui").iterdir():
            if path.is_file() and apk.read(f"assets/{path.name}") != path.read_bytes():
                raise RuntimeError(f"Ressource périmée {path.name}")
    DIST.mkdir(exist_ok=True)
    mobile = DIST / f"Filiroh-Android-{VERSION}.apk"
    shutil.copyfile(built, mobile)
    code = archive("Filiroh-Sources-Windows-Android.zip", ROOT, source_files())
    licenses = notices("aarch64-linux-android", DIST / "Composants-Android.txt")
    manifest = "".join(f"{sha256(p.read_bytes()).hexdigest()}  {p.name}\n"
                       for p in (mobile, code, licenses))
    (DIST / "SHA256-Android.txt").write_text(manifest, encoding="ascii")
    print(manifest)


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--android", action="store_true", help="Livrer uniquement l’APK local et les sources")
    if parser.parse_args().android:
        deliver_android()
        raise SystemExit
    home = Path.home()
    flags = ["-Ctarget-feature=+crt-static", f"--remap-path-prefix={home}=/build",
             f"--remap-path-prefix={home.as_posix()}=/build"]
    subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "filiroh"],
                   cwd=ROOT, check=True, env={**os.environ, "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags)})
    APP.mkdir(parents=True, exist_ok=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    shutil.copyfile(target / TARGET / "release" / "filiroh.exe", BIN)
    guide = APP / "Mode d'emploi.txt"
    shutil.copyfile(ROOT / "Mode d'emploi.txt", guide)
    launcher = APP / "Filiroh-Portable.cmd"
    launcher.write_text((ROOT / launcher.name).read_text(encoding="ascii"), encoding="ascii", newline="\r\n")
    portable = archive("Filiroh-Windows-x64.zip", DIST, [BIN, launcher, guide, notices()])
    sources = source_files()
    code = archive("Filiroh-sources.zip", ROOT, sources)
    manifest = "".join(f"{sha256(p.read_bytes()).hexdigest()}  {p.relative_to(DIST).as_posix()}\n"
                       for p in (BIN, portable, code))
    (DIST / "SHA256.txt").write_text(manifest, encoding="ascii")
    print(manifest)
