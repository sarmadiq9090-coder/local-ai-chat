//! Background model downloads (owner feedback 2026-11-29: closing the Models
//! dialog stopped the download).
//!
//! The server owns every download: a job lives here, independent of any HTTP
//! response, until it is done, failed or canceled. One job runs at a time; the
//! others wait in the queue. The UI polls [`Manager::list`]. Each file goes
//! through [`super::download::fetch`] (resume, free-space check, SHA-256);
//! canceling keeps the `.part` for the next start.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::watch;

use super::download::{self, DlError};

/// The process-wide download manager.
pub static MANAGER: LazyLock<Manager> = LazyLock::new(Manager::default);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Downloading,
    Verifying,
    Done,
    Failed,
    Canceled,
}

impl JobState {
    pub fn active(self) -> bool {
        matches!(
            self,
            JobState::Queued | JobState::Downloading | JobState::Verifying
        )
    }
}

/// One file of a job.
#[derive(Clone, Debug)]
pub struct Target {
    pub dest: PathBuf,
    pub url: String,
    pub size: u64,
    pub sha256: &'static str,
    /// An engine zip ([`super::extras`]): extracted after the download, then removed.
    pub unpack: Option<Unpack>,
}

/// What to take out of an engine zip (from its embedded pin).
#[derive(Clone, Debug)]
pub struct Unpack {
    /// The engine folder (`...\engine\whisper`).
    pub dir: PathBuf,
    /// Folder of the files inside the zip (`""` or ending in `/`).
    pub prefix: String,
    pub ship: Vec<String>,
    /// Moved in last; its presence means the engine is installed.
    pub last: String,
}

impl Target {
    /// Nothing left to do for this file.
    fn complete(&self) -> bool {
        match &self.unpack {
            Some(u) => u.dir.join(&u.last).is_file(),
            None => std::fs::metadata(&self.dest).is_ok_and(|m| m.len() == self.size),
        }
    }
}

/// Runs once after a job succeeded (e.g. restart the model with its new vision file).
pub type After = Pin<Box<dyn Future<Output = ()> + Send>>;

#[derive(Clone, Debug, Serialize)]
pub struct Job {
    /// Catalog id.
    pub id: &'static str,
    pub name: &'static str,
    pub state: JobState,
    /// Bytes on disk so far (all files of the job).
    pub done: u64,
    pub total: u64,
    /// Bytes per second over the last second (0 when unknown).
    pub speed: u64,
    pub error: Option<String>,
    pub code: Option<&'static str>,
    #[serde(skip)]
    targets: Vec<Target>,
    #[serde(skip)]
    cancel: Arc<watch::Sender<bool>>,
}

#[derive(Default)]
pub struct Manager {
    jobs: Mutex<Vec<Job>>,
    /// The worker task is running (it drains the queue).
    worker: Mutex<bool>,
    after: Mutex<Vec<(&'static str, After)>>,
}

impl Manager {
    /// All jobs, oldest first. Finished ones stay until the same id starts again.
    pub fn list(&self) -> Vec<Job> {
        self.jobs.lock().unwrap().clone()
    }

    pub fn is_active(&self, id: &str) -> bool {
        self.jobs
            .lock()
            .unwrap()
            .iter()
            .any(|j| j.id == id && j.state.active())
    }

    /// Queue `targets` as job `id` (or return the job already queued/running).
    pub fn start(
        &'static self,
        http: &reqwest::Client,
        id: &'static str,
        name: &'static str,
        targets: Vec<Target>,
        after: Option<After>,
    ) -> Job {
        let job = {
            let mut jobs = self.jobs.lock().unwrap();
            if let Some(j) = jobs.iter().find(|j| j.id == id && j.state.active()) {
                return j.clone();
            }
            jobs.retain(|j| j.id != id);
            // Files already complete are not part of the job: fetching only a model's vision
            // file must not show "15.8 GB / 16.9 GB (93%)" from the model next to it.
            let targets: Vec<Target> = targets.into_iter().filter(|t| !t.complete()).collect();
            let done = targets
                .iter()
                .map(|t| {
                    let have = |p: &std::path::Path| std::fs::metadata(p).map_or(0, |m| m.len());
                    if have(&t.dest) == t.size {
                        t.size
                    } else {
                        have(&download::part_path(&t.dest)).min(t.size)
                    }
                })
                .sum();
            let job = Job {
                id,
                name,
                state: JobState::Queued,
                done,
                total: targets.iter().map(|t| t.size).sum(),
                speed: 0,
                error: None,
                code: None,
                targets,
                cancel: Arc::new(watch::channel(false).0),
            };
            jobs.push(job.clone());
            job
        };
        if let Some(a) = after {
            self.after.lock().unwrap().push((id, a));
        }
        let mut w = self.worker.lock().unwrap();
        if !*w {
            *w = true;
            let http = http.clone();
            tokio::spawn(async move { self.work(http).await });
        }
        job
    }

    /// Stop job `id` (a queued one never starts). Returns false when there is none.
    pub fn cancel(&self, id: &str) -> bool {
        let mut jobs = self.jobs.lock().unwrap();
        let Some(j) = jobs.iter_mut().find(|j| j.id == id && j.state.active()) else {
            return false;
        };
        if j.state == JobState::Queued {
            j.state = JobState::Canceled;
        }
        let _ = j.cancel.send(true);
        true
    }

    fn update(&self, id: &str, f: impl FnOnce(&mut Job)) {
        if let Some(j) = self
            .jobs
            .lock()
            .unwrap()
            .iter_mut()
            .find(|j| j.id == id && j.state.active())
        {
            f(j);
        }
    }

    /// Run queued jobs one by one until the queue is empty.
    async fn work(&'static self, http: reqwest::Client) {
        loop {
            let next = {
                // The worker flag is cleared under the same lock order as start() takes them.
                let mut jobs = self.jobs.lock().unwrap();
                match jobs.iter_mut().find(|j| j.state == JobState::Queued) {
                    Some(j) => {
                        j.state = JobState::Downloading;
                        Some((j.id, j.targets.clone(), j.cancel.subscribe()))
                    }
                    None => {
                        *self.worker.lock().unwrap() = false;
                        None
                    }
                }
            };
            let Some((id, targets, cancel)) = next else {
                return;
            };
            let r = self.run(&http, id, &targets, cancel).await;
            let after = {
                let mut a = self.after.lock().unwrap();
                let pos = a.iter().position(|(i, _)| *i == id);
                pos.map(|p| a.remove(p).1)
            };
            match r {
                Ok(()) => {
                    self.update(id, |j| {
                        j.state = JobState::Done;
                        j.done = j.total;
                        j.speed = 0;
                    });
                    if let Some(a) = after {
                        a.await;
                    }
                }
                Err(e) => {
                    if !matches!(e, DlError::Canceled) {
                        eprintln!("download {id}: {e}");
                    }
                    self.update(id, |j| {
                        j.speed = 0;
                        if matches!(e, DlError::Canceled) {
                            j.state = JobState::Canceled;
                        } else {
                            j.state = JobState::Failed;
                            j.error = Some(e.to_string());
                            j.code = Some(e.code());
                        }
                    });
                }
            }
        }
    }

    async fn run(
        &self,
        http: &reqwest::Client,
        id: &str,
        targets: &[Target],
        cancel: watch::Receiver<bool>,
    ) -> Result<(), DlError> {
        let mut before = 0u64;
        for t in targets {
            // Two speech models queued together: the second finds the engine installed.
            if t.complete() {
                before += t.size;
                continue;
            }
            let zip_ready = std::fs::metadata(&t.dest).is_ok_and(|m| m.len() == t.size);
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut window: Option<(Instant, u64)> = None;
            let progress = |d: u64| {
                let now = Instant::now();
                let (t0, b0) = *window.get_or_insert((now, d));
                let speed = (now - t0 >= Duration::from_secs(1)).then(|| {
                    window = Some((now, d));
                    ((d - b0) as f64 / (now - t0).as_secs_f64()) as u64
                });
                if d == t.size || speed.is_some() || last.elapsed() >= Duration::from_millis(250) {
                    last = now;
                    self.update(id, |j| {
                        j.done = before + d;
                        j.state = if d == t.size {
                            JobState::Verifying
                        } else {
                            JobState::Downloading
                        };
                        if let Some(s) = speed {
                            j.speed = s;
                        }
                    });
                }
            };
            let mut rx = cancel.clone();
            let stop = async move {
                if rx.wait_for(|c| *c).await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            if !zip_ready {
                download::fetch(http, &t.url, &t.dest, t.size, t.sha256, progress, stop).await?;
            }
            if let Some(u) = &t.unpack {
                self.update(id, |j| j.state = JobState::Verifying);
                let r = unpack(&t.dest, u.clone()).await;
                // Verified before use; a zip that would not extract is fetched again next time.
                let _ = std::fs::remove_file(&t.dest);
                r?;
            }
            before += t.size;
        }
        Ok(())
    }
}

/// Extract `u.ship` from the verified engine zip `zip` ([`super::install`]).
#[cfg(not(feature = "store"))]
async fn unpack(zip: &std::path::Path, u: Unpack) -> Result<(), DlError> {
    let zip = zip.to_path_buf();
    tokio::task::spawn_blocking(move || {
        super::install::extract_listed_from(&zip, &u.prefix, &u.ship, &u.dir, &u.last)
    })
    .await
    .map_err(|e| DlError::Io(std::io::Error::other(e)))?
    .map(|_| ())
}

/// The Store package ships its engines; nothing is ever unpacked at run time.
#[cfg(feature = "store")]
async fn unpack(_: &std::path::Path, _: Unpack) -> Result<(), DlError> {
    Err(DlError::Io(std::io::Error::other(
        "engines ship in the package",
    )))
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::engine::download::tests::fixture;

    fn leak() -> &'static Manager {
        Box::leak(Box::new(Manager::default()))
    }

    async fn wait(m: &Manager, id: &str) -> Job {
        for _ in 0..200 {
            let j = m.list().into_iter().find(|j| j.id == id).unwrap();
            if !j.state.active() {
                return j;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("job {id} did not finish");
    }

    #[tokio::test]
    async fn jobs_run_in_the_background_one_at_a_time() {
        let d: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let sha: String = Sha256::digest(&d)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let sha: &'static str = Box::leak(sha.into_boxed_str());
        let (url, _f) = fixture(d.clone(), 0).await;
        let dir = std::env::temp_dir().join(format!("lemon-jobs-{}", uuid::Uuid::new_v4()));
        let m = leak();
        let http = reqwest::Client::new();
        let t = |n: &str| Target {
            dest: dir.join(n),
            url: url.clone(),
            size: d.len() as u64,
            sha256: sha,
            unpack: None,
        };
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f2 = flag.clone();
        let a = m.start(
            &http,
            "a",
            "A",
            vec![t("a.gguf"), t("mmproj-a.gguf")],
            Some(Box::pin(async move {
                f2.store(true, std::sync::atomic::Ordering::SeqCst)
            })),
        );
        assert_eq!(a.total, 2 * d.len() as u64);
        let b = m.start(&http, "b", "B", vec![t("b.gguf")], None);
        assert_eq!(b.state, JobState::Queued);
        // Starting the same id again returns the running job.
        assert!(m.start(&http, "a", "A", vec![], None).total > 0);
        let a = wait(m, "a").await;
        assert_eq!(a.state, JobState::Done, "{a:?}");
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(wait(m, "b").await.state, JobState::Done);
        assert_eq!(std::fs::read(dir.join("mmproj-a.gguf")).unwrap(), d);
        // Only the missing vision file counts when the model is already there.
        std::fs::remove_file(dir.join("mmproj-a.gguf")).unwrap();
        let v = m.start(&http, "a", "A", vec![t("a.gguf"), t("mmproj-a.gguf")], None);
        assert_eq!((v.done, v.total), (0, d.len() as u64));
        assert_eq!(wait(m, "a").await.state, JobState::Done);
        // A queued job that is canceled never starts.
        std::fs::remove_file(dir.join("b.gguf")).unwrap();
        m.start(&http, "slow", "S", vec![t("c.gguf")], None);
        m.start(&http, "b", "B", vec![t("b.gguf")], None);
        assert!(m.cancel("b"));
        assert_eq!(wait(m, "b").await.state, JobState::Canceled);
        assert_eq!(wait(m, "slow").await.state, JobState::Done);
        assert!(!dir.join("b.gguf").exists());
        assert!(!m.cancel("nope"));
        // A wrong checksum fails with its code.
        let bad = Target {
            sha256: "00",
            ..t("bad.gguf")
        };
        m.start(&http, "bad", "Bad", vec![bad], None);
        let j = wait(m, "bad").await;
        assert_eq!((j.state, j.code), (JobState::Failed, Some("checksum")));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// An engine zip in a job is extracted (only the listed files, from its folder)
    /// before the job is done, and the zip is removed.
    #[cfg(not(feature = "store"))]
    #[tokio::test]
    async fn an_engine_zip_is_unpacked_inside_the_job() {
        let zip = crate::engine::install::tests::make_zip(
            &[
                ("Release/whisper-server.exe", b"server"),
                ("Release/whisper.dll", b"dll"),
                ("Release/whisper-cli.exe", b"not shipped"),
                ("whisper.dll", b"wrong folder"),
            ],
            true,
        );
        let sha: String = Sha256::digest(&zip)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let size = zip.len() as u64;
        let (url, _f) = fixture(zip, 0).await;
        let dir = std::env::temp_dir().join(format!("lemon-jobs-{}", uuid::Uuid::new_v4()));
        let engine = dir.join("engine").join("whisper");
        let t = Target {
            dest: dir.join("engine-download").join("w.zip"),
            url,
            size,
            sha256: Box::leak(sha.into_boxed_str()),
            unpack: Some(Unpack {
                dir: engine.clone(),
                prefix: "Release/".into(),
                ship: vec!["whisper-server.exe".into(), "whisper.dll".into()],
                last: "whisper-server.exe".into(),
            }),
        };
        let m = leak();
        m.start(&reqwest::Client::new(), "w", "W", vec![t.clone()], None);
        assert_eq!(wait(m, "w").await.state, JobState::Done);
        assert_eq!(std::fs::read(engine.join("whisper.dll")).unwrap(), b"dll");
        assert!(engine.join("whisper-server.exe").is_file());
        assert!(!engine.join("whisper-cli.exe").exists());
        assert!(!t.dest.exists(), "zip removed");
        // Installed: a second job with the same engine has nothing to fetch.
        assert_eq!(
            m.start(&reqwest::Client::new(), "w", "W", vec![t], None)
                .total,
            0
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
