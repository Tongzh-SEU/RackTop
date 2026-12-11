# Independent network capacity sampling

Ordinary snapshots execute local-only `df -l`. Network mounts are discovered from `/proc/self/mountinfo`, without `stat`, `readlink -f`, `df` or directory enumeration on those mount paths. Each visible network mount (up to 16) gets an independent detached capacity worker. The storage page reads results every 30 seconds while visible; directory ownership scans keep their existing daily/manual schedule.

## Remote lifecycle

- A private, owner-checked `0700` directory under local `/tmp/racktop-disks-<uid>` stores locks, last attempt times and successful results. HOME is not used for these locks. Symlink or unsafe cache directories fail closed.
- The key includes the mount namespace and complete mountinfo record, so replacing a mount does not reuse its old capacity.
- An inherited `flock` descriptor excludes duplicate queries across client processes using the same remote UID and mount namespace. The lock inode is never removed or replaced. A timeout is not treated as proof that the remote worker exited.
- Workers use GNU `timeout -k 1 3 df ... -- <mount>`, with stdin/stdout/stderr detached from SSH. A surviving `df` keeps the inherited descriptor, including when its timeout parent exits. Its mount cannot launch another worker until the descriptor closes. Other mounts continue independently.
- Attempts have a 30-second minimum interval, including manual refreshes and failures. Successful records are atomically replaced. Failures preserve the last successful values and remote timestamp; the UI marks failed/older-than-60-second records as cached. Successful retries clear that marker.
- Before the first successful sample, no capacity is fabricated. The mount appears on a later snapshot once a successful result exists. Unmounts stop returning its cache; old cache files are not automatically deleted because removing an active lock would break exclusion.

## Directory usage safety

Network capacity does not require recursive ownership scanning. Network mounts are omitted from the UI's ownership-scan requests and rejected again remotely. The mount table is checked before accessing the mount or any candidate HOME/user directory. Candidates containing network/autofs/unknown mounts or symlink components are skipped before `readlink`, `stat` and `du`. No unknown ownership is reported as zero. The legacy HOME cleanup and snapshot history heartbeat also avoid network HOME access.

## Compatibility and boundaries

Remote hosts require Linux mountinfo and GNU df/timeout, util-linux flock, sha256sum and nohup. These are already common collector prerequisites; no Python runtime dependency was added to the product. Missing prerequisites preserve local sampling but skip network capacity. The integration test runner itself uses Python 3.

Locking is per remote UID and mount namespace, not cross-account or cross-host. Old RackTop clients and unrelated tools are not governed by these locks. A genuinely uninterruptible kernel task cannot be made to exit by a timeout. Concurrent remounts/symlink changes after preflight remain an OS-level race. Local disk failures, GPU-query stalls and other SSH features are outside this fix.

Cached capacity and recursive user distribution have separate timestamps. Network mounts display capacity and the last successful time, with user distribution unavailable. Old snapshots remain readable through optional/defaulted fields.

## Reproduce

```sh
python3 scripts/test-network-capacity.py
npm test -- --maxWorkers=2
npm run build
cargo test --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=1
```

The Python suite must run on Linux. It uses actual GNU df/timeout/flock and private temporary paths without root, mounting NFS, or contacting production systems. Its escaped child models the inherited-lock property of a query surviving its timeout; it is not a real NFS outage test.
