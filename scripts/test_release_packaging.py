"""Exercise the local Windows package entry point without applying tweaks."""

import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]


class ReleasePackagingTests(unittest.TestCase):
    def test_local_gui_and_cli_build_profiles_match_release_pipeline(self):
        script = (ROOT / "scripts/release.ps1").read_text(encoding="utf-8")
        workflow = (ROOT / ".github/workflows/release.yml").read_text(encoding="utf-8")
        for command in (
                "cargo build --profile release-gui --locked -p win-tweak-tool -p win-tweak-gui",
                "cargo build --release --locked -p win-tweak-cli",
                "cargo run --profile release-gui --locked -p win-tweak-gui "
                "--features worker-panic-smoke --example worker_panic_smoke"):
            self.assertIn(command, script)
            self.assertIn(command, workflow)
        self.assertIn("'target\\release-gui'", script)
        self.assertIn("'target\\release'", script)

    @unittest.skipUnless(os.name == "nt", "Windows PowerShell parser required")
    def test_windows_powershell_can_parse_scripts(self):
        parser = (
            "$ErrorActionPreference='Stop'; foreach($p in "
            "@('scripts/release.ps1','scripts/package-portable.ps1','scripts/file-sha256.ps1')) {"
            "$tokens=$null; $errors=$null;"
            "[void][System.Management.Automation.Language.Parser]::ParseFile("
            "(Resolve-Path $p).Path,[ref]$tokens,[ref]$errors);"
            "if($errors.Count){throw ($errors -join [Environment]::NewLine)}}"
        )
        subprocess.run(["powershell.exe", "-NoProfile", "-NonInteractive",
                        "-Command", parser], cwd=ROOT, check=True)

    @unittest.skipUnless(os.name == "nt", "Windows PowerShell packaging required")
    def test_portable_zip_bytes_manifest_and_hash(self):
        with tempfile.TemporaryDirectory() as temp:
            tmp = Path(temp)
            subprocess.run(["cargo", "build", "--profile", "release-gui", "--locked",
                            "-p", "win-tweak-tool"], cwd=ROOT, check=True)
            exe = ROOT / "target/release-gui/win-tweak-tool.exe"
            self.assertTrue(exe.is_file(), f"Missing release-gui executable: {exe}")
            for shell in ("powershell.exe", "pwsh.exe"):
                with self.subTest(shell=shell):
                    out = tmp / shell
                    subprocess.run([shell, "-NoProfile", "-NonInteractive",
                                    "-ExecutionPolicy", "Bypass", "-File",
                                    str(ROOT / "scripts/package-portable.ps1"),
                                    "-BinaryPath", str(exe), "-OutputDir", str(out)],
                                   cwd=ROOT, check=True)
                    (archive,) = out.glob("*.zip")
                    with ZipFile(archive) as files:
                        self.assertEqual(set(files.namelist()), {
                            "win-tweak-tool.exe", "BUILD-INFO.txt", "LICENSE", "START-HERE.md"})
                        self.assertEqual(files.read("win-tweak-tool.exe"), exe.read_bytes())
                        extracted = files.extract("win-tweak-tool.exe", out / "unpacked")
                        version = subprocess.check_output([extracted, "--version"], cwd=tmp)
                        self.assertTrue(version.strip(), "Extracted GUI binary did not report a version")
                        sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT).strip()
                        self.assertIn(b"Source HEAD: " + sha + b"\n", files.read("BUILD-INFO.txt"))
                    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
                    self.assertEqual(Path(str(archive) + ".sha256").read_text().strip(),
                                     f"{digest}  {archive.name}")


if __name__ == "__main__":
    unittest.main()
