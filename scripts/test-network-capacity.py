#!/usr/bin/env python3
"""Linux integration tests: real GNU timeout/df and flock; no mounts or root needed.
Run: python3 scripts/test-network-capacity.py
The surviving-lock case models an uninterruptible child; it is not a real NFS fault.
"""
import concurrent.futures
import os
from pathlib import Path
import signal
import sys
import subprocess
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[1]
SAFETY = (ROOT / "src-tauri/assets/mount-safety.sh").read_text()
CAPACITY = (ROOT / "src-tauri/assets/network-capacity.sh").read_text()


def wait_for(check, seconds=8):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if check():
            return
        time.sleep(.03)
    raise AssertionError("condition did not become true")


class NetworkCapacity(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="racktop-capacity-test-")
        self.path = Path(self.temp.name)
        self.bin = self.path / "bin"
        self.bin.mkdir()
        self.home = self.path / "home"
        self.home.mkdir()
        self.info = self.path / "mountinfo"
        self.log = self.path / "calls"
        self.log.touch()
        self.state = self.path / "state"
        self.safety = SAFETY.replace('/tmp/racktop-disks-$uid', str(self.state))
        self.env = dict(os.environ, PATH=f"{self.bin}:{Path(sys.executable).parent}:/usr/bin:/bin", HOME=str(self.home),
                        RACKTOP_MOUNTINFO=str(self.info), TEST_ROOT=str(self.path))
        self.mounts([("/net/healthy", "nfs4"), ("/net/slow", "cifs")])
        self.tool("df", r'''#!/bin/sh
for mount do :; done
printf '%s\n' "$mount" >> "$TEST_ROOT/calls"
name=${mount##*/}
mode=$(cat "$TEST_ROOT/$name" 2>/dev/null || printf healthy)
case "$mode" in
  fail) exit 1 ;;
  invalid) printf 'header\n100 invalid 60\n'; exit 0 ;;
  blocked)
    python3 -c '
import os, time
from pathlib import Path
if os.fork() == 0:
    os.setsid()
    for fd in (0,1,2):
        os.dup2(os.open("/dev/null", os.O_RDWR), fd)
    root=Path(os.environ["TEST_ROOT"])
    (root/"survivor").write_text(str(os.getpid()))
    while not (root/"release").exists(): time.sleep(.03)
    os._exit(0)
'
    sleep 60 ;;
  delayed) sleep .3 ;;
esac
printf '1K-blocks Used Available\n100 40 60\n'
''')

    def tearDown(self):
        (self.path / "release").touch()
        # Only PIDs created by this fixture; no production or host processes.
        survivor = self.path / "survivor"
        if survivor.exists():
            try:
                os.kill(int(survivor.read_text()), signal.SIGKILL)
            except ProcessLookupError:
                pass
        time.sleep(.05)
        self.temp.cleanup()

    def tool(self, name, script):
        f = self.bin / name
        f.write_text(script)
        f.chmod(0o700)

    def mounts(self, mounts):
        rows = ['1 0 8:1 / / rw - ext4 /dev/test rw']
        rows += [f'{n+2} 1 0:{n+1} / {mount.replace(" ", chr(92)+"040")} rw - {kind} server:/share rw'
                 for n, (mount, kind) in enumerate(mounts)]
        self.info.write_text('\n'.join(rows) + '\n')

    def run_script(self, script, timeout=2):
        return subprocess.run(['sh', '-s'], input=script, env=self.env,
                              capture_output=True, text=True, timeout=timeout)

    def collect(self):
        result = self.run_script(self.safety + CAPACITY + '\nracktop_network_capacity\n')
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def results(self):
        return list(self.state.glob('*/result'))

    def allow_retry(self):
        for f in self.state.glob('*/attempt'):
            f.write_text('0\n')

    def test_real_gnu_df_result_and_space_in_mount_path(self):
        mount = self.path / 'healthy share'
        mount.mkdir()
        self.mounts([(str(mount), 'nfs4')])
        self.tool('df', '#!/bin/sh\nexec /usr/bin/df "$@"\n')
        self.collect()
        wait_for(lambda: len(self.results()) == 1)
        row = self.collect().strip().split('|')
        self.assertEqual(row[0], str(mount))
        self.assertGreater(int(row[2]), 0)
        self.assertGreater(int(row[5]), 0)
        self.assertEqual(row[6], '0')

    def test_concurrent_clients_share_one_worker_per_mount(self):
        (self.path / 'healthy').write_text('delayed')
        (self.path / 'slow').write_text('delayed')
        with concurrent.futures.ThreadPoolExecutor(max_workers=12) as pool:
            list(pool.map(lambda _: self.collect(), range(24)))
        wait_for(lambda: len(self.results()) == 2)
        self.assertCountEqual(self.log.read_text().splitlines(), ['/net/healthy', '/net/slow'])

    def test_surviving_child_keeps_lock_and_does_not_block_other_mount(self):
        (self.path / 'slow').write_text('blocked')
        started = time.monotonic()
        self.collect()
        self.assertLess(time.monotonic()-started, 2)
        wait_for(lambda: (self.path / 'survivor').exists())
        wait_for(lambda: len(self.results()) == 1)
        # Wait for the actual GNU timeout, while its escaped child retains FD 9.
        wait_for(lambda: any(f.read_text().strip() == 'failed' for f in self.state.glob('*/outcome')))
        self.allow_retry()
        for _ in range(10): self.collect()
        wait_for(lambda: self.log.read_text().count('/net/healthy\n') == 2)
        self.assertEqual(self.log.read_text().count('/net/slow\n'), 1)
        (self.path / 'slow').write_text('healthy')
        (self.path / 'release').touch()
        time.sleep(.1)
        self.allow_retry()
        self.collect()
        wait_for(lambda: len(self.results()) == 2)
        self.assertIn('/net/slow|40|100|60||', self.collect())

    def test_failures_keep_last_capacity_and_timestamp_then_recover(self):
        self.collect()
        wait_for(lambda: len(self.results()) == 2)
        before = {f.parent: f.read_text() for f in self.results()}
        (self.path / 'healthy').write_text('fail')
        self.allow_retry()
        self.collect()
        wait_for(lambda: any(f.read_text().strip() == 'failed' for f in self.state.glob('*/outcome')))
        row = next(r for r in self.collect().splitlines() if r.startswith('/net/healthy|'))
        self.assertTrue(row.endswith('|1'), row)
        for parent, text in before.items():
            if (parent / 'outcome').read_text().strip() == 'failed':
                self.assertEqual((parent / 'result').read_text(), text)
        (self.path / 'healthy').write_text('healthy')
        self.allow_retry()
        self.collect()
        wait_for(lambda: all(f.read_text().strip() == 'success' for f in self.state.glob('*/outcome')))
        self.assertTrue(next(r for r in self.collect().splitlines() if r.startswith('/net/healthy|')).endswith('|0'))

    def test_remount_identity_does_not_reuse_old_capacity(self):
        self.collect()
        wait_for(lambda: len(self.results()) == 2)
        (self.path / 'healthy').write_text('fail')
        self.info.write_text(self.info.read_text().replace('server:/share', 'other:/share'))
        self.assertEqual(self.collect(), '')

    def test_untrusted_state_symlink_is_rejected(self):
        target = self.path / 'other'
        target.mkdir()
        self.state.symlink_to(target)
        self.assertEqual(self.collect(), '')
        self.assertEqual(list(target.iterdir()), [])
        self.assertEqual(self.log.read_text(), '')

    def test_mount_guard_rejects_network_autofs_symlinks_and_nested_mounts(self):
        self.mounts([('/net', 'nfs4'), ('/auto', 'autofs'), (str(self.home / 'remote'), 'cifs')])
        alias = self.path / 'alias'
        alias.symlink_to('/net')
        for path, tree in [('/net', 0), ('/net/child', 0), ('/auto/user', 0), (str(alias), 0), (str(self.home), 1), ('/tmp/../net', 0)]:
            result = self.run_script(self.safety + f'\nracktop_local_path "{path}" {tree}\n')
            self.assertNotEqual(result.returncode, 0, path)
        self.assertEqual(self.run_script(self.safety + '\nracktop_local_path /tmp\n').returncode, 0)

    def test_usage_refuses_network_before_home_readlink_stat_or_du(self):
        for tool in ['id', 'readlink', 'stat', 'du', 'df']:
            self.tool(tool, '#!/bin/sh\necho touched >> "$TEST_ROOT/unsafe"; exit 1\n')
        usage = (ROOT / 'src-tauri/assets/disk-usage.sh').read_text()
        result = self.run_script(self.safety + '\nset -- --mount /net/slow /unused\n' + usage)
        self.assertEqual(result.stdout, 'unrecognized\n')
        self.assertFalse((self.path / 'unsafe').exists())

    def test_snapshot_stays_responsive_with_unavailable_network_home(self):
        self.mounts([(str(self.home), 'nfs4'), ('/net/slow', 'cifs')])
        (self.path / 'slow').write_text('blocked')
        source = (ROOT / 'src-tauri/src/collector.rs').read_text()
        body = source.split('r#"export LANG=C LC_ALL=C;', 1)[1].split('"#);', 1)[0]
        ascend = (ROOT / 'src-tauri/assets/ascend-collector.sh').read_text()
        # Stub only GPU discovery, not the Linux CPU/memory or disk helpers.
        result = self.run_script(ascend + self.safety + CAPACITY + '\nRACKTOP_INCLUDE_PROCESSES=0\nexport LANG=C LC_ALL=C;' + body, timeout=5)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('__RACKTOP_MEM__', result.stdout)
        self.assertIn('__RACKTOP_END__', result.stdout)
        self.assertFalse((self.home / '.racktop').exists())
        wait_for(lambda: (self.path / 'survivor').exists())


if __name__ == '__main__':
    unittest.main(verbosity=2)
