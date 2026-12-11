use std::{
    collections::HashMap,
    sync::{Arc, Mutex, Weak},
};
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard, OwnedSemaphorePermit, Semaphore};

const MAX_LIVE_COLLECTIONS: usize = 4;

/// Shared by all live snapshot invocations in this desktop process.
/// Disk scans, terminals and other clients have their own lifecycles.
pub struct CollectionLimiter {
    servers: Mutex<HashMap<String, Weak<AsyncMutex<()>>>>,
    slots: Arc<Semaphore>,
}

impl Default for CollectionLimiter {
    fn default() -> Self {
        Self {
            servers: Mutex::default(),
            slots: Arc::new(Semaphore::new(MAX_LIVE_COLLECTIONS)),
        }
    }
}

#[derive(Debug)]
pub struct CollectionPermit {
    _slot: OwnedSemaphorePermit,
    _server: OwnedMutexGuard<()>,
}

impl CollectionLimiter {
    pub async fn prepare<T, F>(&self, server_id: &str, prepare: F) -> Result<(CollectionPermit, T), String>
    where
        T: Send + 'static,
        F: FnOnce() -> Result<T, String> + Send + 'static,
    {
        let server = {
            let mut servers = self.servers.lock().map_err(|error| error.to_string())?;
            // Retain only active or queued IDs, including after a server is removed.
            servers.retain(|_, entry| entry.strong_count() > 0);
            match servers.get(server_id).and_then(Weak::upgrade) {
                Some(server) => server,
                None => {
                    let server = Arc::new(AsyncMutex::new(()));
                    servers.insert(server_id.into(), Arc::downgrade(&server));
                    server
                }
            }
        };
        // Credentials can block on a native dialog. Keep them off async workers
        // and out of the global SSH budget. The blocking task owns the server
        // guard: cancelling its caller cannot launch a duplicate prompt while
        // the original native request is still waiting.
        let server = server.lock_owned().await;
        let (server, prepared) = tokio::task::spawn_blocking(move || {
            let prepared = prepare();
            (server, prepared)
        })
        .await
        .map_err(|error| format!("采集准备失败：{error}"))?;
        let prepared = prepared?;
        let slot = self.slots.clone().acquire_owned().await.map_err(|error| error.to_string())?;
        Ok((CollectionPermit { _slot: slot, _server: server }, prepared))
    }

    #[cfg(test)]
    async fn acquire(&self, server_id: &str) -> Result<CollectionPermit, String> {
        self.prepare(server_id, || Ok(())).await.map(|(permit, ())| permit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::time::timeout;

    #[tokio::test]
    async fn bounds_active_collections_and_releases_capacity() {
        let limiter = CollectionLimiter::default();
        let mut active = Vec::new();
        for id in 0..MAX_LIVE_COLLECTIONS {
            active.push(limiter.acquire(&id.to_string()).await.unwrap());
        }
        let mut fifth = Box::pin(limiter.acquire("fifth"));
        assert!(timeout(Duration::from_millis(20), &mut fifth).await.is_err());
        active.pop();
        let _fifth = timeout(Duration::from_secs(1), fifth).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn same_server_waits_without_taking_another_global_slot() {
        let limiter = CollectionLimiter::default();
        let first = limiter.acquire("same").await.unwrap();
        let mut second = Box::pin(limiter.acquire("same"));
        assert!(timeout(Duration::from_millis(20), &mut second).await.is_err());
        let mut others = Vec::new();
        for id in 0..MAX_LIVE_COLLECTIONS - 1 {
            others.push(timeout(Duration::from_secs(1), limiter.acquire(&id.to_string())).await.unwrap().unwrap());
        }
        drop(first);
        let _second = timeout(Duration::from_secs(1), second).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn cancelling_a_global_waiter_releases_its_server_lock() {
        let limiter = CollectionLimiter::default();
        let mut active = Vec::new();
        for id in 0..MAX_LIVE_COLLECTIONS {
            active.push(limiter.acquire(&id.to_string()).await.unwrap());
        }
        assert!(timeout(Duration::from_millis(20), limiter.acquire("cancelled")).await.is_err());
        active.pop();
        let _retry = timeout(Duration::from_secs(1), limiter.acquire("cancelled")).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn cancelling_a_same_server_waiter_does_not_block_later_requests() {
        let limiter = CollectionLimiter::default();
        let first = limiter.acquire("same").await.unwrap();
        assert!(timeout(Duration::from_millis(20), limiter.acquire("same")).await.is_err());
        drop(first);
        let _retry = timeout(Duration::from_secs(1), limiter.acquire("same")).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn completed_server_entries_are_pruned() {
        let limiter = CollectionLimiter::default();
        for id in 0..100 {
            drop(limiter.acquire(&id.to_string()).await.unwrap());
        }
        let _last = limiter.acquire("last").await.unwrap();
        assert_eq!(limiter.servers.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn pending_credentials_do_not_occupy_any_ssh_slots() {
        let limiter = Arc::new(CollectionLimiter::default());
        let (release, wait) = std::sync::mpsc::channel();
        let (started, ready) = tokio::sync::oneshot::channel();
        let other = limiter.clone();
        let prompt = tokio::spawn(async move {
            other.prepare("prompt", move || {
                let _ = started.send(());
                wait.recv_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
                Err::<(), _>("credential access denied".into())
            }).await
        });
        ready.await.unwrap();
        let mut active = Vec::new();
        for id in 0..MAX_LIVE_COLLECTIONS {
            active.push(timeout(Duration::from_secs(1), limiter.acquire(&id.to_string())).await.unwrap().unwrap());
        }
        release.send(()).unwrap();
        assert!(prompt.await.unwrap().is_err());
        drop(active);
        let _retry = timeout(Duration::from_secs(1), limiter.acquire("prompt")).await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn cancelled_credential_request_keeps_its_server_reserved_until_prompt_exits() {
        let limiter = Arc::new(CollectionLimiter::default());
        let (release, wait) = std::sync::mpsc::channel();
        let (started, ready) = tokio::sync::oneshot::channel();
        let other = limiter.clone();
        let prompt = tokio::spawn(async move {
            other.prepare("prompt", move || {
                let _ = started.send(());
                wait.recv_timeout(Duration::from_secs(5)).map_err(|e| e.to_string())?;
                Ok(())
            }).await
        });
        ready.await.unwrap();
        prompt.abort();
        assert!(prompt.await.unwrap_err().is_cancelled());
        let mut retry = Box::pin(limiter.acquire("prompt"));
        assert!(timeout(Duration::from_millis(20), &mut retry).await.is_err());
        let _unrelated = timeout(Duration::from_secs(1), limiter.acquire("unrelated")).await.unwrap().unwrap();
        release.send(()).unwrap();
        let _retry = timeout(Duration::from_secs(1), retry).await.unwrap().unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn storm_with_failures_and_cancellations_recovers_all_capacity() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let limiter = Arc::new(CollectionLimiter::default());
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let mut tasks = Vec::new();
        for index in 0..240 {
            let (limiter, active, peak) = (limiter.clone(), active.clone(), peak.clone());
            tasks.push(tokio::spawn(async move {
                let result = limiter.prepare(&(index % 24).to_string(), move || {
                    if index % 13 == 0 { Err("credential denied".into()) } else { Ok(()) }
                }).await;
                let Ok((_permit, ())) = result else { return };
                struct Active(Arc<AtomicUsize>);
                impl Drop for Active { fn drop(&mut self) { self.0.fetch_sub(1, Ordering::SeqCst); } }
                let count = active.fetch_add(1, Ordering::SeqCst) + 1;
                let _active = Active(active);
                peak.fetch_max(count, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(3)).await;
            }));
        }
        for (index, task) in tasks.iter().enumerate() { if index % 7 == 0 { task.abort(); } }
        for task in tasks { let _ = task.await; }
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(peak.load(Ordering::SeqCst) <= MAX_LIVE_COLLECTIONS);
        let mut permits = Vec::new();
        for index in 0..MAX_LIVE_COLLECTIONS {
            permits.push(timeout(Duration::from_secs(1), limiter.acquire(&format!("recovered-{index}"))).await.unwrap().unwrap());
        }
    }

    #[tokio::test]
    async fn failed_or_panicking_preparation_releases_server_reservation() {
        let limiter = CollectionLimiter::default();
        assert!(limiter.prepare("same", || Err::<(), _>("denied".into())).await.is_err());
        assert!(limiter.prepare("same", || -> Result<(), String> { panic!("fixture") }).await.is_err());
        let _next = timeout(Duration::from_secs(1), limiter.acquire("same")).await.unwrap().unwrap();
    }

    // Explicitly opt in with an isolated OpenSSH fixture, never a production host.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires RACKTOP_TEST_SSH_PORT and RACKTOP_TEST_SSH_KEY for a localhost fixture"]
    async fn actual_ssh_storm_is_bounded_on_the_remote_side() {
        use crate::collector::run_ssh_script;
        use tokio::process::Command;
        fn command() -> Command {
            let mut cmd = Command::new("ssh");
            cmd.args(["-F", "/dev/null", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "ConnectTimeout=3", "-p"])
                .arg(std::env::var("RACKTOP_TEST_SSH_PORT").expect("fixture port"))
                .arg("-i").arg(std::env::var("RACKTOP_TEST_SSH_KEY").expect("fixture key"));
            cmd
        }
        let state = format!("/tmp/racktop-admission-{}", uuid::Uuid::new_v4());
        let limiter = Arc::new(CollectionLimiter::default());
        let mut tasks = tokio::task::JoinSet::new();
        for index in 0..48 {
            let limiter = limiter.clone();
            let state = state.clone();
            tasks.spawn(async move {
                let id = (index % 12).to_string();
                let _permit = limiter.acquire(&id).await.unwrap();
                let script = format!(r#"python3 - '{state}' '{id}' <<'PY'
import fcntl, json, sys, time
path, ident = sys.argv[1:]
def update(delta):
    with open(path, 'a+') as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        f.seek(0)
        raw=f.read()
        state=json.loads(raw) if raw else dict(active=0, peak=0, per={{}}, duplicate=False, completed=0)
        state['active']+=delta
        state['peak']=max(state['peak'], state['active'])
        state['per'][ident]=state['per'].get(ident, 0)+delta
        state['duplicate'] |= state['per'][ident]>1
        state['completed'] += int(delta<0)
        f.seek(0); f.truncate(); json.dump(state,f)
update(1)
time.sleep(.08)
update(-1)
PY
"#);
                run_ssh_script(command(), "tester@127.0.0.1", &script, Duration::from_secs(10), "fixture timed out").await.unwrap();
            });
        }
        while let Some(result) = tasks.join_next().await { result.unwrap(); }
        let result = run_ssh_script(command(), "tester@127.0.0.1", &format!("cat '{state}'"), Duration::from_secs(5), "fixture timed out").await.unwrap();
        let state: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(state["completed"], 48);
        assert_eq!(state["active"], 0);
        assert_eq!(state["duplicate"], false);
        let peak = state["peak"].as_u64().unwrap();
        assert!(peak > 1 && peak <= MAX_LIVE_COLLECTIONS as u64, "{state}");
        eprintln!("actual SSH fixture: {state}");
        for script in ["sleep 5", "exit 12"] {
            let permit = limiter.acquire("failure").await.unwrap();
            assert!(run_ssh_script(command(), "tester@127.0.0.1", script, Duration::from_millis(200), "fixture timed out").await.is_err());
            drop(permit);
            drop(timeout(Duration::from_secs(1), limiter.acquire("failure")).await.unwrap().unwrap());
        }
        let permit = limiter.acquire("cancel").await.unwrap();
        let running = tokio::spawn(async move {
            let _permit = permit;
            run_ssh_script(command(), "tester@127.0.0.1", "sleep 5", Duration::from_secs(10), "fixture timed out").await
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        running.abort();
        assert!(running.await.unwrap_err().is_cancelled());
        drop(timeout(Duration::from_secs(1), limiter.acquire("cancel")).await.unwrap().unwrap());
    }

}
