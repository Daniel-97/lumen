"""Exercise installation in temporary HOME/XDG directories, never the desktop."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]


class InstallTest(unittest.TestCase):
    def test_desktop_launcher_and_uninstall(self):
        with tempfile.TemporaryDirectory(prefix="lumen-install-") as directory:
            base = Path(directory)
            source = base / "source"
            for name in ("scripts/install.sh", "packaging/lumen-daemon.service",
                         "packaging/lumen-panel.desktop", "crates/lumen-panel/ui/icons/lumen.png"):
                destination = source / name
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / name, destination)
            binaries = source / "target/release"
            binaries.mkdir(parents=True)
            for name in ("lumen-cli", "lumen-panel"):
                (binaries / name).write_text("#!/bin/sh\nprintf launched > \"$HOME/launched\"\n")
            tools = base / "tools"
            tools.mkdir()
            systemctl = tools / "systemctl"
            systemctl.write_text("#!/bin/sh\nexit 0\n")
            systemctl.chmod(0o755)
            home = base / "home"
            home.mkdir()
            data = base / "custom data"
            # Reserved Exec characters must stay literal, never shell commands.
            bin_dir = base / 'bin with spaces "quotes" $dollar %percent `tick` \\slash'
            env = dict(os.environ, HOME=str(home), XDG_DATA_HOME=str(data),
                       XDG_CONFIG_HOME=str(base / "config"), LUMEN_BIN_DIR=str(bin_dir),
                       PATH=f"{tools}:{os.environ['PATH']}")
            script = source / "scripts/install.sh"
            subprocess.run(["bash", script, "--no-build"], env=env, check=True, capture_output=True)
            desktop = data / "applications/lumen-panel.desktop"
            icon = data / "icons/hicolor/256x256/apps/lumen-panel.png"
            contents = desktop.read_text()
            self.assertIn("Name=Lumen\n", contents)
            self.assertIn("Icon=lumen-panel\n", contents)
            self.assertIn("Terminal=false\n", contents)
            self.assertEqual(contents.count("\nExec="), 1)
            self.assertEqual(icon.read_bytes(), (ROOT / "crates/lumen-panel/ui/icons/lumen.png").read_bytes())
            expected = str(bin_dir / "lumen-panel")
            for char in ("\\", '"', "`", "$"):
                expected = expected.replace(char, "\\" + char)
            expected = expected.replace("%", "%%").replace("\\", "\\\\")
            self.assertIn(f'Exec=/usr/bin/env "{expected}"\n', contents)
            validator = shutil.which("desktop-file-validate")
            if validator:
                subprocess.run([validator, desktop], check=True, capture_output=True)
            # Use the actual desktop parser when GLib's CLI is installed.
            launcher = shutil.which("gio")
            if launcher:
                subprocess.run([launcher, "launch", desktop],
                               env=env, check=True, capture_output=True)
                deadline = time.monotonic() + 3
                while not (home / "launched").exists() and time.monotonic() < deadline:
                    time.sleep(0.05)
                self.assertEqual((home / "launched").read_text(), "launched")
            unrelated = data / "applications/keep.desktop"
            unrelated.write_text("unrelated")
            subprocess.run(["bash", script, "--uninstall"], env=env, check=True, capture_output=True)
            self.assertFalse(desktop.exists())
            self.assertFalse(icon.exists())
            self.assertFalse((bin_dir / "lumen-panel").exists())
            self.assertEqual(unrelated.read_text(), "unrelated")
            fallback_env = env.copy()
            fallback_env.pop("XDG_DATA_HOME")
            fallback_env.pop("XDG_CONFIG_HOME")
            subprocess.run(["bash", script, "--no-build"], env=fallback_env,
                           check=True, capture_output=True)
            default_desktop = home / ".local/share/applications/lumen-panel.desktop"
            self.assertTrue(default_desktop.is_file())
            subprocess.run(["bash", script, "--uninstall"], env=fallback_env,
                           check=True, capture_output=True)
            self.assertFalse(default_desktop.exists())


if __name__ == "__main__":
    unittest.main()
