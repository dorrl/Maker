"""Package an existing Windows x64 release with the Windows SDK."""

import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import tomllib
import uuid


ROOT = Path(__file__).resolve().parents[1]
RELEASE = ROOT / "target" / "release"
OUTPUT = ROOT / "target" / "installer"
UPGRADE_CODE = uuid.UUID("fa539406-7e62-4bf7-af59-b58e31e87651")


def guid(value):
    return "{" + str(value).upper() + "}"


def write_table(work, name, columns, types, keys, rows):
    records = [columns, types, (name, *keys), *rows]
    contents = "\n".join("\t".join(map(str, record)) for record in records) + "\n"
    (work / f"{name[:8]}.idt").write_text(contents, encoding="ascii", newline="\r\n")


def association_rows():
    # Keep the install marker separate from the settings toggle. Windows
    # Installer owns only the installed ProgIDs, never Maker Portable's.
    yield ("MakerPath", 1, r"Software\Maker\Installer", "Executable", "[#MakerExe]", "MakerExe")
    spec = ROOT / "packaging"
    templates = (spec / "associations.txt").read_text(encoding="ascii").splitlines()
    types = (spec / "file_types.txt").read_text(encoding="ascii").splitlines()
    variables = dict(id="Maker", name="Maker", exe="[#MakerExe]")
    entries = []
    for line in types:
        icon, *extensions = line.split()
        for ext in extensions:
            entries.extend(row.format(**variables, ext=ext, type=ext.upper(), icon=icon)
                           for row in templates if "{ext}" in row)
    entries.extend(row.format(**variables) for row in templates if "{ext}" not in row)
    for index, row in enumerate(entries):
        key, name, value = row.split("|")
        # Format an absent private property as an empty REG_SZ for OpenWithProgids.
        # A null MSI Value field has special key creation/deletion semantics.
        yield (f"Association{index}", 1, key, name, value or "[MakerEmpty]", "MakerExe")


def write_package_tables(work, version, files):
    def table(name, columns, types, keys, rows):
        write_table(work, name, columns.split(), types.split(), keys.split(), rows)

    table("Property", "Property Value", "s72 l0", "Property", [
        ("ProductCode", guid(uuid.uuid5(UPGRADE_CODE, version))),
        ("UpgradeCode", guid(UPGRADE_CODE)),
        ("ProductName", "Maker"),
        ("ProductVersion", version),
        ("ProductLanguage", 1033),
        ("Manufacturer", "dorrl"),
        ("ARPNOMODIFY", 1),
        ("ARPNOREPAIR", 1),
        ("MSIRESTARTMANAGERCONTROL", "DisableShutdown"),
        ("SecureCustomProperties", "OLDERMAKER;NEWERMAKER"),
    ])
    table("Directory", "Directory Directory_Parent DefaultDir", "s72 S72 l255", "Directory", [
        ("TARGETDIR", "", "SourceDir"),
        ("LocalAppDataFolder", "TARGETDIR", "."),
        ("ProgramsFolder", "LocalAppDataFolder", "Programs"),
        ("INSTALLFOLDER", "ProgramsFolder", "Maker"),
        ("PdfNotices", "INSTALLFOLDER", "PDFIUMLI|pdfium-licenses"),
        ("PdfThirdPartyNotices", "PdfNotices", "licenses"),
        ("ProgramMenuFolder", "TARGETDIR", "."),
    ])
    table("Component", "Component ComponentId Directory_ Attributes Condition KeyPath",
          "s72 S38 s72 i2 S255 S72", "Component", [
              (key, guid(uuid.uuid5(UPGRADE_CODE, f"{folder}/{name}")), folder, 260, "", key)
              for key, folder, name, _ in files
          ] + [
              ("MakerShortcut", guid(uuid.uuid5(UPGRADE_CODE, "start-menu-shortcut")),
               "ProgramMenuFolder", 260, "", "ShortcutInstalled"),
          ])
    table("File", "File Component_ FileName FileSize Version Language Attributes Sequence",
          "s72 s72 l255 i4 S72 S20 I2 i2", "File", [
              (key, key, f"F{index:07d}.DAT|{name}", source.stat().st_size, "", "", 0, index)
              for index, (key, _, name, source) in enumerate(files, start=1)
          ])
    table("Feature", "Feature Feature_Parent Title Description Display Level Directory_ Attributes",
          "s38 S38 L64 L255 I2 i2 S72 i2", "Feature", [
              ("Maker", "", "Maker", "Maker and PDF support", 1, 1, "INSTALLFOLDER", 0),
          ])
    table("FeatureComponents", "Feature_ Component_", "s38 s72", "Feature_ Component_",
          [("Maker", key) for key, _, _, _ in files] + [("Maker", "MakerShortcut")])
    table("Media", "DiskId LastSequence DiskPrompt Cabinet VolumeLabel Source",
          "i2 i2 L64 S255 S32 S72", "DiskId", [
              (1, len(files), "", "#maker.cab", "", ""),
          ])
    table("Registry", "Registry Root Key Name Value Component_",
          "s72 i2 l255 L255 L0 s72", "Registry", [
              (key, 1, r"Software\Maker\Installer", key, "#1", key)
              for key, _, _, _ in files
          ] + [("ShortcutInstalled", 1, r"Software\Maker\Installer", "StartMenuShortcut",
                "#1", "MakerShortcut"), *association_rows()])
    table("Shortcut", "Shortcut Directory_ Name Component_ Target Arguments Description Hotkey "
          "Icon_ IconIndex ShowCmd WkDir DisplayResourceDLL DisplayResourceId "
          "DescriptionResourceDLL DescriptionResourceId",
          "s72 s72 l128 s72 s72 S255 L255 I2 S72 I2 I2 S72 S255 I2 S255 I2", "Shortcut", [
              ("MakerStartMenu", "ProgramMenuFolder", "Maker", "MakerShortcut", "[#MakerExe]",
               "", "Maker code editor", "", "", "", 1, "INSTALLFOLDER", "", "", "", ""),
          ])
    table("Upgrade", "UpgradeCode VersionMin VersionMax Language Attributes Remove ActionProperty",
          "s38 S20 S20 S255 i4 S255 s72",
          "UpgradeCode VersionMin VersionMax Language Attributes", [
              (guid(UPGRADE_CODE), "", version, "", 0, "", "OLDERMAKER"),
              (guid(UPGRADE_CODE), version, "", "", 2, "", "NEWERMAKER"),
          ])
    table("LaunchCondition", "Condition Description", "s255 l255", "Condition", [
        ("Installed OR NOT NEWERMAKER", "A newer version of Maker is already installed."),
    ])
    costing = [
        ("CostInitialize", "", 800), ("FileCost", "", 900), ("CostFinalize", "", 1000),
        ("InstallValidate", "", 1400), ("InstallInitialize", "", 1500),
    ]
    table("InstallExecuteSequence", "Action Condition Sequence", "s72 S255 I2", "Action", [
        ("FindRelatedProducts", "", 25), ("LaunchConditions", "", 100),
        *costing,
        # Keep removal inside the install transaction, before it stages replacement files.
        ("RemoveExistingProducts", "NOT Installed AND OLDERMAKER", 1550),
        ("ProcessComponents", "", 1600),
        ("UnpublishFeatures", "", 1800),
        ("RemoveRegistryValues", "", 2600),
        ("RemoveShortcuts", "", 3200),
        ("RemoveFiles", "", 3500),
        ("InstallFiles", "", 4000),
        ("CreateShortcuts", "", 4500),
        ("WriteRegistryValues", "", 5000),
        ("RegisterUser", "", 6000),
        ("RegisterProduct", "", 6100),
        ("PublishFeatures", "", 6300),
        ("PublishProduct", "", 6400),
        ("InstallFinalize", "", 6600),
    ])
    table("AdminExecuteSequence", "Action Condition Sequence", "s72 S255 I2", "Action", [
        *costing,
        ("InstallAdminPackage", "", 3900),
        ("InstallFiles", "", 4000),
        ("InstallFinalize", "", 6600),
    ])


def build():
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise SystemExit("Maker needs a three-part version for Windows Installer.")

    files = [
        ("MakerExe", "INSTALLFOLDER", "maker.exe", RELEASE / "maker.exe"),
        ("Pdfium", "INSTALLFOLDER", "pdfium.dll", RELEASE / "pdfium.dll"),
        ("MakerLicense", "INSTALLFOLDER", "LICENSE.txt", ROOT / "LICENSE"),
        ("PdfLicense", "PdfNotices", "LICENSE", RELEASE / "pdfium-licenses" / "LICENSE"),
        ("PdfVersion", "PdfNotices", "VERSION", RELEASE / "pdfium-licenses" / "VERSION"),
    ]
    notice_folder = ROOT / "vendor" / "pdfium" / "win-x64" / "licenses"
    notices = sorted(notice for notice in notice_folder.iterdir() if notice.is_file())
    if not notices:
        raise SystemExit("PDFium notices are missing. Build the release before packaging.")
    for index, notice in enumerate(notices, start=1):
        files.append((f"Notice{index:03}", "PdfThirdPartyNotices", notice.name, notice))
    for key, _, _, source in files:
        if not source.is_file():
            raise SystemExit(f"Required installer file is missing: {source}")
        if key in {"MakerExe", "Pdfium"}:
            with source.open("rb") as stream:
                stream.seek(0x3c)
                pe_header, = struct.unpack("<I", stream.read(4))
                stream.seek(pe_header)
                if stream.read(6) != b"PE\0\0\x64\x86":
                    raise SystemExit(f"Expected a Windows x64 binary: {source}")

    sdk_root = Path(os.environ["ProgramFiles(x86)"]) / "Windows Kits" / "10" / "bin"
    tools = list(sdk_root.glob("*/x86/MsiDb.exe"))
    if not tools:
        raise SystemExit("Install the Windows SDK's Windows Installer development tools.")
    sdk_db = max(tools, key=lambda tool: tuple(map(int, tool.parents[1].name.split("."))))
    sdk_info = sdk_db.with_name("MsiInfo.exe")
    csc = Path(os.environ["SystemRoot"]) / "Microsoft.NET/Framework64/v4.0.30319/csc.exe"

    OUTPUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="maker-", dir=OUTPUT) as directory:
        work = Path(directory)
        write_package_tables(work, version, files)
        payload = work / "payload"
        payload.mkdir()
        cabinet_entries = []
        for key, _, _, source in files:
            shutil.copyfile(source, payload / key)
            cabinet_entries.append(f"payload\\{key} {key}")
        (work / "cabinet.ddf").write_text("\n".join([
            ".OPTION EXPLICIT", ".Set CabinetNameTemplate=maker.cab", ".Set DiskDirectoryTemplate=.",
            ".Set Cabinet=ON", ".Set Compress=ON", ".Set CompressionType=LZX",
            ".Set CompressionMemory=21", ".Set MaxDiskSize=0", *cabinet_entries, "",
        ]), encoding="ascii", newline="\r\n")
        cabinet = subprocess.run(
            ["makecab.exe", "/F", "cabinet.ddf"], cwd=work, capture_output=True,
        )
        if cabinet.returncode:
            raise SystemExit((cabinet.stdout + cabinet.stderr).decode(errors="replace"))

        package = work / "Maker.msi"
        subprocess.run([sdk_db, "-d", package, "-f", work, "-c", "-i", "*"], check=True)
        subprocess.run([sdk_db, "-d", package, "-a", work / "maker.cab"], check=True)
        subprocess.run([sdk_info, package, "/P", "x64;1033", "/V", guid(uuid.uuid4()), "/G", "500",
                        "/W", "10", "/T", "Maker Setup", "/J", "Maker", "/A", "dorrl"], check=True)

        version_source = work / "AssemblyVersion.cs"
        version_source.write_text(
            f'[assembly: System.Reflection.AssemblyFileVersion("{version}.0")]\n',
            encoding="ascii",
        )
        installer = OUTPUT / f"Maker-Setup-{version}.exe"
        setup = work / installer.name
        package_bytes = package.read_bytes()
        subprocess.run([csc, "/nologo", "/target:winexe", "/platform:x64", "/optimize+",
                        "/codepage:65001", f"/out:{setup}", f"/resource:{package},Maker.msi",
                        ROOT / "packaging" / "Setup.cs", version_source], check=True)
        if package_bytes not in setup.read_bytes():
            raise SystemExit("The setup executable is missing its Windows Installer package.")
        subprocess.run([
            sdk_db, "-d", package, "-x", "maker.cab",
        ], cwd=payload, check=True)
        if (payload / "maker.cab").read_bytes() != (work / "maker.cab").read_bytes():
            raise SystemExit("The Windows Installer package is missing the expected cabinet.")
        setup.replace(installer)
        print(installer)


if __name__ == "__main__":
    build()
