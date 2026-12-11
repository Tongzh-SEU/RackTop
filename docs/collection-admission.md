# Live snapshot admission and retry validation

All `collect_server` callers in one desktop process share four SSH execution slots and a per-saved-server queue. Duplicate requests wait for the server before taking a global slot. Terminal, directory scan, project transfer and remote-history connections are not included. Different saved IDs pointing to one host and other desktop processes have independent budgets.

Credential access runs on a blocking worker before taking an SSH slot. The worker owns the server reservation: cancelling the async caller while a native credential prompt remains open cannot start a second prompt for that ID. Other servers can still collect. Credential failure or panic releases the reservation. Route revisions are checked around credential preparation and after queueing so an edited/deleted server does not start with an old target/credential combination.

Dashboard failures retain the 1/2/5/10/30-second backoff with 0–999ms jitter. Manual dashboard refresh respects that deadline. Successful collection resets the deadline. Other `collect_server` callers get admission control, not the dashboard's retry schedule. Queue wait is additional to the existing 30-second SSH execution timeout. Cancelling a Rust future drops its permits and local SSH child; rejecting/ignoring a JavaScript promise is not cancellation of a Tauri command, and closing local SSH does not prove arbitrary remote commands exited.

## Automated checks

```sh
npm test -- --maxWorkers=2
npm run build
cargo test --manifest-path src-tauri/Cargo.toml --lib -- --test-threads=1
```

The limiter tests cover occupied slots, duplicates, queued/active cancellation, blocked credential callbacks, rejected credentials, panics and 240 mixed requests. Native credential dialogs are represented by a deliberately blocked callback; that test is not an OS Keychain permission-dialog acceptance test.

## Actual OpenSSH fixture

Use a disposable local container, not a production server. The image creates only fixture keys and runs sshd as UID 1000. It does not mount host SSH data. Choose an unused loopback port.

```sh
docker build -t racktop-ssh-test scripts/ssh-regression
docker run -d --name racktop-ssh-test -p 127.0.0.1:22229:2222 racktop-ssh-test
# Copy this disposable fixture key to a private temporary directory, never Git.
docker cp racktop-ssh-test:/fixture/client_key /tmp/racktop-fixture-key
chmod 600 /tmp/racktop-fixture-key
RACKTOP_TEST_SSH_PORT=22229 RACKTOP_TEST_SSH_KEY=/tmp/racktop-fixture-key   cargo test --manifest-path src-tauri/Cargo.toml actual_ssh_storm_is_bounded_on_the_remote_side -- --ignored --nocapture
# Stop this fixture when finished; retain or remove its local test artifacts as appropriate.
docker stop racktop-ssh-test
```

The opt-in test sends 48 actual SSH commands through the production process runner. The fixture records active/peak/per-ID executions under a file lock and asserts a peak at most four, no per-ID overlap and all 48 completions. It then checks actual SSH timeout, command failure, cancellation and recovery. This is controlled localhost concurrency, not a production network storm or Windows/Linux desktop acceptance.
