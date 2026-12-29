//! Ordered work on corners, shared by input reading and timing analysis.

use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;

/// Run a worker-local operation on every corner index and collect in input
/// order, including the choice of error when several corners fail.
pub(crate) fn try_map<T: Send, E: Send, F>(
    count: usize,
    threads: NonZeroUsize,
    make_worker: impl Fn() -> F + Sync,
) -> Result<Vec<T>, E>
where
    F: FnMut(usize) -> Result<T, E>,
{
    let workers = threads.get().min(count);
    if workers <= 1 {
        return (0..count).map(make_worker()).collect();
    }
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::with_capacity(count));
    let run = || {
        let mut work = make_worker();
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= count {
                break;
            }
            let result = work(index);
            done.lock().unwrap().push((index, result));
        }
    };
    thread::scope(|scope| {
        // The caller also drains the queue, including when the OS refuses
        // every extra thread.
        for _ in 1..workers {
            if thread::Builder::new().spawn_scoped(scope, run).is_err() {
                break;
            }
        }
        run();
    });
    let mut done = done.into_inner().unwrap();
    done.sort_unstable_by_key(|&(index, _)| index);
    done.into_iter().map(|(_, result)| result).collect()
}
