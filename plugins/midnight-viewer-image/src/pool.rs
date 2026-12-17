//! A few long-lived threads that draw bands of a reduced view at the same time.
//!
//! Only on Windows, where the worker's AppContainer and job allow a process its own
//! threads. The Linux sandbox that the viewer enters (`midnight_worker_sdk::enter`)
//! ends a process that starts one, so there the pool has no threads and the caller
//! draws every band itself. The threads only read retained, already decoded pixels;
//! no source data reaches them.
use std::sync::mpsc;

type Job = Box<dyn FnOnce() + Send>;

/// At most this many threads draw one view, the caller included.
const MAX_THREADS: usize = 8;

pub(super) struct Pool {
    workers: Vec<mpsc::Sender<Job>>,
}

impl Pool {
    pub fn new() -> Self {
        let wanted = if cfg!(windows) {
            std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(MAX_THREADS)
                .saturating_sub(1)
        } else {
            0
        };
        let mut workers = Vec::with_capacity(wanted);
        for index in 0..wanted {
            let (sender, jobs) = mpsc::channel::<Job>();
            let started = std::thread::Builder::new()
                .name(format!("reduce-{index}"))
                .spawn(move || {
                    for job in jobs {
                        job();
                    }
                });
            // A thread that cannot start leaves its bands to the caller.
            if started.is_err() {
                break;
            }
            workers.push(sender);
        }
        Self { workers }
    }

    /// The number of threads besides the caller.
    pub fn workers(&self) -> usize {
        self.workers.len()
    }

    /// Run `job` on worker `index`. Returns the job when that worker is gone, so the
    /// caller can run it itself.
    pub fn run(&self, index: usize, job: Job) -> Result<(), Job> {
        match self.workers.get(index) {
            Some(worker) => worker.send(job).map_err(|error| error.0),
            None => Err(job),
        }
    }
}
