#!/usr/bin/env python3
"""Phase 7 backup/restore test for Latch (HardPatch).

Build first:  cargo build
Run:          python3 tests/backup_restore_test.py

Flow: fresh vault with a fake secret, backup, change the vault, restore and
confirm the safety .bak copy exists and the change is gone, then wipe the
whole LATCH_HOME, restore again, prove a wrong password is refused, unlock
with the right password, and confirm the secret is still there by name and
mask only. D-Bus is pointed nowhere so the keystore file path is exercised
deterministically and nothing touches the real system keyring. Output only
ever shows PASS/FAIL lines, never secret values.
"""

import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SECRET_NAME = "LATCH_TEST_KEY"
SECRET_VALUE = "sk-test-SECRET-1234567890"
SECOND_NAME = "SECOND_KEY"
SECOND_VALUE = "sk-second-SECRET-abcdefghij"
PASSWORD = "test-password-123"


def main():
    repo = Path(__file__).resolve().parent.parent
    binary = os.environ.get("LATCH_BIN", str(repo / "target" / "debug" / "latch"))
    if not Path(binary).exists():
        print(f"binary not found at {binary}; run cargo build first")
        return 2

    root = Path(tempfile.mkdtemp(prefix="latch-backup-root-"))
    home = root / "home"
    home.mkdir(parents=True)
    backup = root / "backup.enc"
    base_env = dict(os.environ, LATCH_HOME=str(home), DBUS_SESSION_BUS_ADDRESS="/nonexistent")
    results = []

    def run(args, extra_env=None, input_text=None, check=True):
        env = dict(base_env)
        if extra_env:
            env.update(extra_env)
        r = subprocess.run([binary, *args], env=env, input=input_text,
                           capture_output=True, text=True, timeout=60)
        out = (r.stdout or "") + (r.stderr or "")
        if check and r.returncode != 0:
            print(f"setup step failed: latch {' '.join(args)} -> rc={r.returncode}")
            raise SystemExit(2)
        return r.returncode, out

    def report(label, ok):
        results.append(ok)
        print(f"{'PASS' if ok else 'FAIL'} {label}")

    try:
        run(["init"], {"LATCH_PASSWORD": PASSWORD})
        run(["secret", "set", SECRET_NAME], {"LATCH_SECRET_VALUE": SECRET_VALUE})

        _, before = run(["secret", "list"])
        report("secret listed by name after set", SECRET_NAME in before and SECRET_VALUE not in before)

        run(["backup", str(backup)])
        data = backup.read_bytes() if backup.exists() else b""
        report("backup exists, encrypted, no plain secret inside",
               backup.exists() and data.startswith(b"LATCH1\n") and SECRET_VALUE.encode() not in data)
        report("no keystore file inside the backup destination",
               backup.is_file() and not Path(str(backup) + ".key").exists())

        run(["secret", "set", SECOND_NAME], {"LATCH_SECRET_VALUE": SECOND_VALUE})
        run(["restore", str(backup)], input_text="yes\n")
        report("restore over current vault made a .bak copy", (home / "vault.enc.bak").exists())
        _, after_restore = run(["secret", "list"])
        report("restore rolled the vault back to the backup",
               SECRET_NAME in after_restore and SECOND_NAME not in after_restore
               and SECRET_VALUE not in after_restore and SECOND_VALUE not in after_restore)

        shutil.rmtree(home)
        home.mkdir(parents=True)
        run(["restore", str(backup)], input_text="yes\n")
        report("wipe then restore recreates the vault file", (home / "vault.enc").exists())

        rc, _ = run(["unlock"], {"LATCH_PASSWORD": "wrong-password-999"}, check=False)
        report("wrong password refused after wipe", rc != 0)

        run(["unlock"], {"LATCH_PASSWORD": PASSWORD})
        _, unlocked = run(["secret", "list"])
        report("password unlock after wipe shows the secret by name and mask only",
               SECRET_NAME in unlocked and SECRET_VALUE not in unlocked)
    finally:
        shutil.rmtree(root, ignore_errors=True)

    passed = sum(1 for r in results if r)
    print(f"---\n{passed}/{len(results)} passed")
    return 0 if passed == len(results) else 1


if __name__ == "__main__":
    raise SystemExit(main())
