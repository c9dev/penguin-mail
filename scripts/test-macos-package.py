#!/usr/bin/env python3
"""Exercise missing signing settings and dependency resolution without Apple credentials."""

import importlib.util
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
import unittest
from unittest.mock import patch

scripts = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("bundle", scripts / "bundle-macos.py")
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)


spec = importlib.util.spec_from_file_location("release_jobs", scripts / "mac-release-jobs.py")
release_jobs = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release_jobs)

APP_ID = "io.github.c9dev.PenguinMail"
# What each word in macos/App/edition names the two apps.
EDITIONS = {
    "preview": {"app-name": "Penguin Mail Preview", "app-id": APP_ID + ".Preview",
                "gtk-name": "Penguin Mail", "gtk-id": APP_ID},
    "main": {"app-name": "Penguin Mail", "app-id": APP_ID,
             "gtk-name": "Penguin Mail (Legacy)", "gtk-id": APP_ID + ".Legacy"},
}


def set_edition(root, edition):
    """Gives the tree at `root` the script that names the apps, set to `edition`."""
    (root / "scripts").mkdir(exist_ok=True)
    shutil.copy2(scripts / "mac-edition.sh", root / "scripts")
    (root / "macos/App").mkdir(parents=True, exist_ok=True)
    (root / "macos/App/edition").write_text(edition + "\n")


class Packaging(unittest.TestCase):
    def test_one_word_names_both_apps(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            ask = lambda what: subprocess.run([str(root / "scripts/mac-edition.sh"), what],
                                              capture_output=True, text=True)
            for edition, names in EDITIONS.items():
                set_edition(root, edition)
                for what, name in names.items():
                    self.assertEqual(ask(what).stdout, name + "\n")
                self.assertNotEqual(ask("name").returncode, 0)
            set_edition(root, "beta")
            answer = ask("app-name")
            self.assertNotEqual(answer.returncode, 0)
            self.assertIn("beta", answer.stderr)

    def test_the_bundle_asks_macos_to_mark_the_files_it_saves(self):
        # Without the key a saved attachment opens with no downloaded-file warning.
        script = (scripts / "install-macos.sh").read_text()
        self.assertIn("<key>LSFileQuarantineEnabled</key><true/>", script)

    @unittest.skipUnless(os.uname().sysname == "Darwin", "NSBundle is a macOS API")
    def test_local_install_keeps_the_executable_in_its_app_bundle(self):
        for edition, names in EDITIONS.items():
            with self.subTest(edition):
                self.install_locally(edition, names)

    def install_locally(self, edition, names):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            set_edition(root, edition)
            shutil.copy2(scripts / "install-macos.sh", root / "scripts")
            (root / "Cargo.toml").write_text('version = "1.2.3"\n')
            binary = root / "target/release/penguin-mail"
            binary.parent.mkdir(parents=True)
            source = root / "probe.m"
            source.write_text('''#import <Foundation/Foundation.h>
int main(void) {
    @autoreleasepool {
        NSBundle *bundle = NSBundle.mainBundle;
        if (![bundle.bundleIdentifier isEqualToString:@"IDENTIFIER"])
            return 1;
        NSString *actual = [NSProcessInfo.processInfo.arguments[0] stringByResolvingSymlinksInPath];
        if (![bundle.executablePath.stringByResolvingSymlinksInPath isEqualToString:actual])
            return 2;
    }
    return 0;
}
'''.replace("IDENTIFIER", names["gtk-id"]))
            subprocess.run(["clang", "-framework", "Foundation", str(source), "-o", str(binary)], check=True)
            commands = root / "bin"
            commands.mkdir()
            for name, body in {
                "cargo": "exit 0\n",
                "brew": 'if [ "$1" = --prefix ]; then echo "/test/Homebrew prefix"; fi\n',
                "rsvg-convert": 'while [ "$1" != -o ]; do shift; done; touch "$2"\n',
                "iconutil": 'while [ "$1" != -o ]; do shift; done; touch "$2"\n',
            }.items():
                command = commands / name
                command.write_text("#!/bin/sh\n" + body)
                command.chmod(0o755)
            env = os.environ | {"PATH": str(commands) + ":" + os.environ["PATH"], "APP_DIR": str(root)}
            subprocess.run([str(root / "scripts/install-macos.sh")], env=env, check=True, capture_output=True)
            app = root / "Penguin Mail.app"
            info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
            self.assertEqual(info["LSEnvironment"]["XDG_DATA_DIRS"], "/test/Homebrew prefix/share:/usr/local/share:/usr/share")
            self.assertEqual(info["CFBundleIdentifier"], names["gtk-id"])
            self.assertEqual(info["CFBundleName"], names["gtk-name"])
            self.assertEqual(info["CFBundleDisplayName"], names["gtk-name"])
            self.assertEqual(info["LSMinimumSystemVersion"], "14.0")
            self.assertIs(info["LSFileQuarantineEnabled"], True)
            subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)], check=True)
            subprocess.run([str(app / "Contents/MacOS" / info["CFBundleExecutable"])], check=True)

    def test_dependency_paths_resolve_from_the_owner(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            library = root / "lib example.dylib"
            library.touch()
            owner = root / "page"
            self.assertEqual(bundle.resolve("@loader_path/lib example.dylib", owner, owner), library)
            with patch.object(bundle, "rpaths", return_value=["@loader_path"]):
                self.assertEqual(bundle.resolve("@rpath/lib example.dylib", owner, owner), library)
            with self.assertRaises(RuntimeError):
                bundle.resolve("missing.dylib", owner, owner)

    @unittest.skipUnless(os.uname().sysname == "Darwin", "PlistBuddy is a macOS tool")
    def test_missing_or_partial_credentials_skip_apple_and_keep_signing_failures(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            commands = root / "bin"
            commands.mkdir()
            app = root / "Penguin Mail.app"
            (app / "Contents/Frameworks").mkdir(parents=True)
            (app / "Contents/Frameworks/example.dylib").touch()
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps(
                {"CFBundleShortVersionString": "1.2.3", "CFBundleIdentifier": APP_ID}))
            for name, body in {
                "codesign": '#!/bin/sh\nexit "${SIGN_EXIT:-0}"\n',
                "ditto": '#!/bin/bash\ntouch "${@: -1}"\n',
                "security": '#!/bin/sh\nexit 99\n',
                "xcrun": '#!/bin/sh\nexit 99\n',
            }.items():
                script = commands / name
                script.write_text(body)
                script.chmod(0o755)
            env = {k: v for k, v in os.environ.items() if not k.startswith(("APPLE_", "MACOS_CERTIFICATE"))}
            env["PATH"] = str(commands) + ":" + env["PATH"]
            for certificate in ("", "partial-settings"):
                env["MACOS_CERTIFICATE_P12"] = certificate
                result = subprocess.run([str(scripts / "sign-macos.sh"), str(app), str(root)],
                                        env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn("unsigned", result.stdout)
            self.assertEqual(len(list(root.glob("*-unsigned.zip"))), 1, result.stdout + str(list(root.iterdir())))
            env["SIGN_EXIT"] = "42"
            result = subprocess.run([str(scripts / "sign-macos.sh"), str(app), str(root)],
                                    env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 42)

    @unittest.skipUnless(os.uname().sysname == "Darwin", "PlistBuddy is a macOS tool")
    def test_the_zip_is_named_for_the_app_and_the_arch_in_it(self):
        here = os.uname().machine
        # The SwiftUI app has no Frameworks folder, and its Intel build comes
        # from an Apple silicon runner.
        for identifier, frameworks, arch, name in [
            (APP_ID, True, None, f"penguin-mail-1.2.3-macos-{here}-unsigned.zip"),
            (APP_ID + ".Legacy", True, None, f"penguin-mail-legacy-1.2.3-macos-{here}-unsigned.zip"),
            (APP_ID + ".Preview", False, "x86_64", "penguin-mail-preview-1.2.3-macos-x86_64-unsigned.zip"),
        ]:
            with self.subTest(identifier), tempfile.TemporaryDirectory() as folder:
                root = Path(folder).resolve()
                commands = root / "bin"
                commands.mkdir()
                app = root / "Some.app"
                (app / "Contents").mkdir(parents=True)
                if frameworks:
                    (app / "Contents/Frameworks").mkdir()
                (app / "Contents/Info.plist").write_bytes(plistlib.dumps(
                    {"CFBundleShortVersionString": "1.2.3", "CFBundleIdentifier": identifier}))
                for command, body in {
                    "codesign": "#!/bin/sh\nexit 0\n",
                    "ditto": '#!/bin/bash\ntouch "${@: -1}"\n',
                }.items():
                    script = commands / command
                    script.write_text(body)
                    script.chmod(0o755)
                env = {k: v for k, v in os.environ.items()
                       if not k.startswith(("APPLE_", "MACOS_CERTIFICATE", "PENGUIN_MAIL_ARCH"))}
                env["PATH"] = str(commands) + ":" + env["PATH"]
                if arch:
                    env["PENGUIN_MAIL_ARCH"] = arch
                result = subprocess.run([str(scripts / "sign-macos.sh"), str(app), str(root)],
                                        env=env, capture_output=True, text=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual([archive.name for archive in root.glob("*.zip")], [name])

    def cask(self, *names):
        """The cask brew-cask.sh writes for a release of version 1.2.3 with these files."""
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            (root / "scripts").mkdir()
            shutil.copy2(scripts / "brew-cask.sh", root / "scripts")
            answer = root / "repos/c9dev/penguin-mail/releases/tags/v1.2.3"
            answer.parent.mkdir(parents=True)
            answer.write_text(json.dumps({"tag_name": "v1.2.3", "assets": [
                {"name": name, "digest": f"sha256:{at}"} for at, name in enumerate(names)]}))
            env = {k: v for k, v in os.environ.items() if k != "GITHUB_TOKEN"}
            env["GITHUB_API_URL"] = f"file://{root}"
            subprocess.run([str(root / "scripts/brew-cask.sh"), "1.2.3"], env=env, check=True, capture_output=True)
            return (root / "Casks/penguin-mail.rb").read_text()

    def test_the_cask_leaves_the_preview_out(self):
        cask = self.cask("penguin-mail-preview-1.2.3-macos-arm64-unsigned.zip",
                         "penguin-mail-1.2.3-macos-arm64-unsigned.zip")
        self.assertNotIn("preview", cask)
        self.assertIn('sha256 arm:  "1"', cask)
        self.assertIn("/penguin-mail-1.2.3-macos-#{arch}-unsigned.zip", cask)
        self.assertIn('binary "#{appdir}/Penguin Mail.app/Contents/MacOS/penguin-mail"', cask)
        self.assertNotIn("on_sequoia", cask)

    def test_the_cask_keeps_older_systems_on_the_legacy_app(self):
        cask = self.cask("penguin-mail-1.2.3-macos-arm64.zip",
                         "penguin-mail-legacy-1.2.3-macos-arm64.zip")
        older, newer = cask.split("on_sequoia :or_older do")[1].split("on_tahoe :or_newer do")
        self.assertIn("/penguin-mail-legacy-1.2.3-macos-#{arch}.zip", older)
        self.assertIn('sha256 arm: "1"', older)
        self.assertIn("binary", older)
        self.assertIn("/penguin-mail-1.2.3-macos-#{arch}.zip", newer)
        self.assertIn('sha256 arm: "0"', newer)
        self.assertNotIn("binary", newer)

    @unittest.skipUnless(os.uname().sysname == "Darwin", "PlistBuddy is a macOS tool")
    def test_a_notary_rejection_never_produces_a_release_archive(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            commands = root / "bin"
            commands.mkdir()
            app = root / "Penguin Mail.app"
            (app / "Contents/Frameworks").mkdir(parents=True)
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps(
                {"CFBundleShortVersionString": "1.2.3", "CFBundleIdentifier": APP_ID}))
            for name, body in {
                "codesign": '#!/bin/sh\nexit 0\n',
                "ditto": '#!/bin/bash\ntouch "${@: -1}"\n',
                "security": '#!/bin/sh\nif [ "$1" = find-identity ]; then echo \'1) ABCDEF "Developer ID Application: Test"\'; fi\n',
                "xcrun": '#!/bin/sh\nif [ "$1" = notarytool ]; then printf \'{"status":"%s","id":"test"}\\n\' "$NOTARY_STATUS"; fi\n',
                "spctl": '#!/bin/sh\nexit 0\n',
            }.items():
                script = commands / name
                script.write_text(body)
                script.chmod(0o755)
            env = os.environ | {
                "PATH": str(commands) + ":" + os.environ["PATH"],
                "MACOS_CERTIFICATE_P12": "dGVzdA==", "MACOS_CERTIFICATE_PASSWORD": "test",
                "APPLE_ID": "test@example.invalid", "APPLE_TEAM_ID": "TEST",
                "APPLE_APP_SPECIFIC_PASSWORD": "test", "NOTARY_STATUS": "Invalid",
            }
            run = lambda: subprocess.run([str(scripts / "sign-macos.sh"), str(app), str(root)],
                                         env=env, capture_output=True, text=True)
            rejected = run()
            self.assertNotEqual(rejected.returncode, 0)
            self.assertIn("ended with Invalid", rejected.stderr)
            self.assertFalse(list(root.glob("*.zip")))
            env["NOTARY_STATUS"] = "Accepted"
            accepted = run()
            self.assertEqual(accepted.returncode, 0, accepted.stderr)
            archives = list(root.glob("*.zip"))
            self.assertEqual(len(archives), 1)
            self.assertNotIn("unsigned", archives[0].name)


class ReleaseWaits(unittest.TestCase):
    ARM, INTEL = release_jobs.NAMES
    PASSED, FAILED = ("completed", "success"), ("completed", "failure")
    RUNNING, QUEUED = ("in_progress", None), ("queued", None)

    def settle(self, edition, arm, intel, minutes=0):
        return release_jobs.settle(edition, {self.ARM: arm, self.INTEL: intel}, minutes)

    def test_a_preview_never_stops_a_release(self):
        self.assertEqual(self.settle("preview", self.PASSED, self.PASSED)[0], "go")
        answer, words = self.settle("preview", self.FAILED, self.PASSED)
        self.assertEqual(answer, "go")
        self.assertIn("without the preview of: SwiftUI app arm64.", words)
        # The other one still runs, so its zip can make it.
        self.assertIsNone(self.settle("preview", self.FAILED, self.RUNNING, 70)[0])
        # No runner took either.
        self.assertIsNone(self.settle("preview", self.QUEUED, self.QUEUED, 59)[0])
        self.assertEqual(self.settle("preview", self.QUEUED, self.QUEUED, 60)[0], "go")
        self.assertEqual(release_jobs.settle("preview", {}, 60)[0], "go")
        self.assertEqual(self.settle("preview", self.RUNNING, self.QUEUED, 200)[0], "go")

    def test_the_main_app_has_to_build(self):
        self.assertEqual(self.settle("main", self.PASSED, self.PASSED)[0], "go")
        self.assertEqual(self.settle("main", self.PASSED, self.FAILED)[0], "stop")
        self.assertIsNone(self.settle("main", self.PASSED, self.QUEUED, 60)[0])
        self.assertEqual(self.settle("main", self.PASSED, self.QUEUED, 200)[0], "stop")

    def test_a_tag_without_the_app_waits_for_nothing(self):
        self.assertEqual(release_jobs.settle("none", {}, 0)[0], "go")

    def test_the_release_needs_the_answer_and_not_the_build(self):
        workflow = (scripts.parent / ".github/workflows/release.yml").read_text()
        publish = workflow[workflow.index("  publish:\n    name: Publish the release"):]
        needs = publish[publish.index("needs: ["):publish.index("]")]
        self.assertIn("swiftui", needs)
        self.assertNotIn("macos-app", needs)


if __name__ == "__main__":
    unittest.main()
