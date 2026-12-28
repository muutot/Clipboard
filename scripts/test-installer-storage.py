"""Compile the production NSIS storage resolver and test real config files.

All paths and output files are under one temporary directory. Only the extracted
storage helper can delete fixture data; no registry or real uninstall runs.
"""

import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile


def nsis_string(value: Path) -> str:
    return str(value).replace("$", "$$")


def marker_text(project: Path, role: str) -> str:
    key = str(project.resolve()).replace("\\", "/").lower()
    return f"clipboard-resource-root-v1\nproject={key}\nrole={role}\n"


def storage_root_from_result(path: Path) -> str:
    for line in path.read_bytes().decode("utf-16-le").lstrip("\ufeff").splitlines():
        if line.startswith("S|"):
            return line[2:]
    return ""


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--makensis", type=Path, default=Path(os.environ.get("LOCALAPPDATA", ".")) / "tauri/NSIS/makensis.exe")
    args = parser.parse_args()
    source = (Path(__file__).resolve().parents[1] / "src-tauri/windows/installer.nsi").read_text(encoding="utf-8-sig")
    resolver = re.search(r"^Function un\.ResolveStorageRoot\n.*?^FunctionEnd", source, re.M | re.S)
    if resolver is None:
        raise RuntimeError("Missing production storage resolver")
    helper = re.search(r"^Function un\.WriteStorageResolver\n.*?^FunctionEnd", source, re.M | re.S)
    functions = (helper.group() + "\n" if helper else "") + resolver.group()
    cleanup = re.search(r"^Function un\.DeleteStorageAt\n.*?^FunctionEnd", source, re.M | re.S)
    if cleanup is None:
        raise RuntimeError("Missing production storage cleanup helper")
    functions += "\n" + cleanup.group()
    functions = functions.replace("un.", "").replace("${UnStr", "${Str")
    temp_root = Path(tempfile.gettempdir()).resolve()
    with tempfile.TemporaryDirectory(prefix="clipboard-nsis-resolve-", dir=temp_root) as temporary:
        workspace = Path(temporary).resolve()
        assert workspace.parent == temp_root
        cases = []

        def add(name, config, expected=None):
            project = workspace / name
            root = project / "storage"
            marker = root / "database/clipboard.sqlite3"
            marker.parent.mkdir(parents=True)
            marker.write_bytes(b"fixture database")
            if config is not None:
                path = project / "conf/conf.json"
                path.parent.mkdir()
                path.write_text(config, encoding="utf-8")
            if expected is not None and expected != "":
                marker = expected / "database/clipboard.sqlite3"
                marker.parent.mkdir(parents=True, exist_ok=True)
                marker.write_bytes(b"custom fixture database")
            cases.append((name, project, root if expected is None else expected))

        custom = workspace / "custom"
        add("missing-config", None)
        add("compact-slashes", json.dumps({"storage": {"dataDirectory": custom.as_posix()}}, separators=(",", ":")), custom / "storage")
        add("pretty-windows", json.dumps({"storage": {"dataDirectory": str(custom)}}, indent=2), custom / "storage")
        add("multiline-property", '{"storage":{"dataDirectory"\n:\n' + json.dumps(str(custom)) + '}}', custom / "storage")
        unicode_root = workspace / "\u4e2d\u6587 $name's directory"
        add("unicode-path", json.dumps({"storage": {"dataDirectory": str(unicode_root)}}, ensure_ascii=False, indent=2), unicode_root / "storage")
        misleading = workspace / "mystorage"
        (misleading / "files").mkdir(parents=True)
        (misleading / "files/foreign.txt").write_text("foreign", encoding="utf-8")
        add("storage-suffix-parent", json.dumps({"storage": {"dataDirectory": misleading.as_posix()}}, separators=(",", ":")), misleading / "storage")
        add("exact-storage-leaf", json.dumps({"storage": {"dataDirectory": (custom / "storage").as_posix()}}, separators=(",", ":")), custom / "storage")
        add("case-sensitive-leaf", json.dumps({"storage": {"dataDirectory": (custom / "Storage").as_posix()}}, separators=(",", ":")), custom / "Storage/storage")
        add("invalid-json", '{"storage":{"dataDirectory":"broken', "")
        add("unrelated-property", json.dumps({"general": {"dataDirectory": custom.as_posix()}, "storage": {}}, separators=(",", ":")))
        add("wrong-type", '{"storage":{"dataDirectory":42}}', "")
        add("relative-path", '{"storage":{"dataDirectory":"relative"}}', "")
        add("null-directory", '{"storage":{"dataDirectory":null}}')
        add("fallback-default", '{}')
        add("fallback-custom", json.dumps({"storage": {"dataDirectory": custom.as_posix()}}, indent=2), custom / "storage")

        custom_cases = []

        def add_custom(name, valid_image, valid_file):
            project = workspace / name
            storage = project / "storage"
            (storage / "database").mkdir(parents=True)
            (storage / "database/clipboard.sqlite3").write_bytes(b"fixture database")
            image = workspace / (name + "-images")
            files = workspace / (name + "-files")
            image.mkdir()
            files.mkdir()
            (image / "keep.txt").write_text("image", encoding="utf-8")
            (files / "keep.txt").write_text("files", encoding="utf-8")
            (image / ".clipboard-resource-root").write_bytes(
                (marker_text(project, "image") if valid_image else "foreign marker").encode("utf-8")
            )
            (files / ".clipboard-resource-root").write_bytes(
                (marker_text(project, "file") if valid_file else "foreign marker").encode("utf-8")
            )
            config = project / "conf/conf.json"
            config.parent.mkdir()
            config.write_text(
                json.dumps(
                    {
                        "storage": {
                            "dataDirectory": str(project),
                            "imageStoragePath": str(image),
                            "fileStoragePath": str(files),
                        }
                    }
                ),
                encoding="utf-8",
            )
            custom_cases.append((name, project, image, files, valid_image, valid_file))

        add_custom("custom-owned", True, True)
        add_custom("custom-invalid-markers", False, False)

        executable = workspace / "resolve-test.exe"
        fixture = workspace / "resolve-test.nsi"
        calls = "".join(
            f'StrCpy $INSTDIR "{nsis_string(workspace / "separate-install" if name.startswith("fallback-") else project)}"\nStrCpy $UninstallProjectRoot "{nsis_string(project)}"\nCall ResolveStorageRoot\nFileOpen $9 "{nsis_string(workspace / (name + ".result"))}" w\nFileWriteUTF16LE $9 "S|$UninstallStorageRoot"\nFileClose $9\n'
            for name, project, _ in cases
        )
        cleanup_cases = []
        for data in (0, 1):
            for models in (0, 1):
                project = workspace / f"cleanup-{data}-{models}"
                storage = workspace / f"cleanup-custom-{data}-{models}" / "storage"
                config = project / "conf/conf.json"
                config.parent.mkdir(parents=True)
                config.write_text(json.dumps({"storage": {"dataDirectory": str(storage)}}), encoding="utf-8")
                original_config = config.read_bytes()
                for folder in ("database", "image", "files", "icons", "models", "unrelated"):
                    marker = storage / folder / "keep.txt"
                    marker.parent.mkdir(parents=True)
                    marker.write_text("fixture", encoding="utf-8")
                # Custom data roots require the same explicit resource ownership
                # as independent image/file roots; these option fixtures are owned.
                for folder, role in (("image", "image"), ("files", "file")):
                    (storage / folder / ".clipboard-resource-root").write_bytes(marker_text(project, role).encode("utf-8"))
                cleanup_cases.append((storage, config, original_config, data, models))
                calls += f'StrCpy $UninstallProjectRoot "{nsis_string(project)}"\nStrCpy $DeleteDataState {data}\nStrCpy $DeleteModelsState {models}\nCall DeleteStorageAt\n'
        default_root_cases = []
        for name, custom_data, explicit_resources, image_owned, file_owned in (
            ("custom-default-unmarked", True, False, False, False),
            ("custom-default-owned", True, False, True, True),
            ("custom-default-mixed", True, False, True, False),
            ("project-default-unmarked", False, False, True, True),
            ("project-explicit-unmarked", False, True, False, False),
        ):
            project = workspace / name
            data_directory = workspace / (name + "-data") if custom_data else project
            storage = data_directory / "storage"
            config = project / "conf/conf.json"
            config.parent.mkdir(parents=True)
            storage_config = {"dataDirectory": str(data_directory)}
            if explicit_resources:
                storage_config.update(imageStoragePath=str(storage / "image"), fileStoragePath=str(storage / "files"))
            config.write_text(json.dumps({"storage": storage_config}), encoding="utf-8")
            for folder in ("database", "image", "files"):
                fixture_path = storage / folder / "keep.txt"
                fixture_path.parent.mkdir(parents=True)
                fixture_path.write_bytes(b"protected fixture")
            for folder, role, owned in (("image", "image", image_owned), ("files", "file", file_owned)):
                if custom_data and owned:
                    (storage / folder / ".clipboard-resource-root").write_bytes(marker_text(project, role).encode("utf-8"))
                elif custom_data and name.endswith("mixed"):
                    (storage / folder / ".clipboard-resource-root").write_bytes(b"foreign marker")
            default_root_cases.append((name, storage, image_owned, file_owned))
            calls += f'StrCpy $UninstallProjectRoot "{nsis_string(project)}"\nStrCpy $DeleteDataState 1\nStrCpy $DeleteModelsState 0\nCall DeleteStorageAt\n'
        for name, project, _, _, _, _ in custom_cases:
            calls += (
                f'StrCpy $UninstallProjectRoot "{nsis_string(project)}"\n'
                f'Call ResolveStorageRoot\n'
                f'FileOpen $9 "{nsis_string(workspace / (name + ".roots"))}" w\n'
                f'FileWriteUTF16LE $9 "$UninstallStorageRoot|$UninstallImageRoot|$UninstallFileRoot"\n'
                f'FileClose $9\n'
                f'StrCpy $DeleteDataState 1\n'
                f'StrCpy $DeleteModelsState 0\n'
                f'Call DeleteStorageAt\n'
            )
        fixture.write_text(
            'Unicode true\nRequestExecutionLevel user\nSilentInstall silent\n'
            '!include LogicLib.nsh\n!include FileFunc.nsh\n'
            f'OutFile "{nsis_string(executable)}"\nVar UninstallStorageRoot\nVar UninstallImageRoot\nVar UninstallFileRoot\nVar UninstallProjectRoot\nVar DeleteDataState\nVar DeleteModelsState\n{functions}\nSection\n{calls}SectionEnd\n', encoding="utf-8")
        subprocess.run([str(args.makensis.resolve()), "/V2", str(fixture)], check=True, timeout=30)
        subprocess.run([str(executable), "/S"], check=True, timeout=180, creationflags=subprocess.CREATE_NO_WINDOW)
        failures = []
        for name, _, expected in cases:
            actual = storage_root_from_result(workspace / (name + ".result"))
            correct = actual == "" if expected == "" else bool(actual) and Path(actual).resolve() == expected.resolve()
            if not correct:
                failures.append(name)
        for name, project, image, files, valid_image, valid_file in custom_cases:
            roots = (
                (workspace / (name + ".roots"))
                .read_bytes()
                .decode("utf-16-le")
                .lstrip("\ufeff")
                .split("|")
            )
            assert len(roots) == 3, f"Unexpected custom roots output: {roots}"
            assert Path(roots[0]).resolve() == (project / "storage").resolve(), f"custom roots: {roots}"
            assert (Path(roots[1]).resolve() == image.resolve()) == valid_image, f"image roots: {roots}, image={image}"
            assert (Path(roots[2]).resolve() == files.resolve()) == valid_file
            assert image.exists() != valid_image, f"Incorrect custom image cleanup: {name}"
            assert files.exists() != valid_file, f"Incorrect custom file cleanup: {name}"
        assert not failures, "Incorrect storage resolution: " + ", ".join(failures)
        for name, storage, image_owned, file_owned in default_root_cases:
            assert not (storage / "database/keep.txt").exists(), f"History not deleted: {name}"
            for folder, owned in (("image", image_owned), ("files", file_owned)):
                assert (storage / folder / "keep.txt").exists() != owned, f"Unowned default resource deleted: {name}/{folder}"
        for storage, config, original_config, data, models in cleanup_cases:
            for folder in ("database", "image", "files", "icons", "models", "unrelated"):
                deleted = bool(models) if folder == "models" else bool(data) if folder != "unrelated" else False
                assert (storage / folder / "keep.txt").exists() != deleted, f"Incorrect cleanup: {data}/{models}/{folder}"
            assert config.read_bytes() == original_config, "Storage cleanup changed configuration"
    print(
        f"PASS: {len(cases)} compiled NSIS storage resolution scenarios, "
        f"{len(custom_cases)} custom-root cases, {len(default_root_cases)} default-root cases and {len(cleanup_cases)} cleanup option combinations"
    )


if __name__ == "__main__":
    main()
