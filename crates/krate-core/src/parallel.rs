//! Small helpers to run independent per-item work on all CPU cores.
//!
//! Built on `std::thread::scope`: scoped threads may borrow data from the
//! caller (no `Arc` or `'static` needed), and are all joined before the scope
//! returns. Results always come back in the order of the input items.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

/// How often the calling thread looks at the counter in the `*_polled` variant.
const POLL_EVERY: Duration = Duration::from_millis(50);

/// Number of worker threads: the core count, between 1 and 8.
fn thread_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .clamp(1, 8)
}

/// Shared engine. Workers call `work` and `worker_progress(done)`; if `poll`
/// is given, the *calling* thread calls it with the finished count whenever
/// that changed, until all workers are done.
fn run<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> Option<R> + Sync,
    worker_progress: impl Fn(usize) + Sync,
    mut poll: Option<&mut dyn FnMut(usize)>,
) -> Vec<R> {
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    // One slot per item, so the order is kept without sorting afterwards.
    let slots: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..thread_count())
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        // Each worker takes the next unclaimed item.
                        let i = next.fetch_add(1, Ordering::SeqCst);
                        let Some(item) = items.get(i) else { break };
                        if let Some(r) = work(item)
                            && let Ok(mut slot) = slots[i].lock()
                        {
                            *slot = Some(r);
                        }
                        worker_progress(done.fetch_add(1, Ordering::SeqCst) + 1);
                    }
                })
            })
            .collect();
        if let Some(poll) = poll.as_mut() {
            let mut last = 0;
            // `is_finished` (rather than `done == len`) also ends the loop
            // if a worker panicked.
            while handles.iter().any(|h| !h.is_finished()) {
                let now = done.load(Ordering::SeqCst);
                if now != last {
                    last = now;
                    poll(now);
                }
                std::thread::sleep(POLL_EVERY);
            }
            let now = done.load(Ordering::SeqCst);
            if now != last {
                poll(now);
            }
        }
    });
    slots
        .into_iter()
        .filter_map(|s| s.into_inner().ok().flatten())
        .collect()
}

/// Run `work` over `items` on all CPU cores and keep what it returns (in the
/// order of `items`, not of completion). `progress(done)` is called as items
/// finish, from worker threads.
pub fn filter_map_parallel<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> Option<R> + Sync,
    progress: impl Fn(usize) + Sync,
) -> Vec<R> {
    run(items, work, progress, None)
}

/// Like [`filter_map_parallel`], but every item gives a result.
pub fn map_parallel<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
    progress: impl Fn(usize) + Sync,
) -> Vec<R> {
    filter_map_parallel(items, |t| Some(work(t)), progress)
}

/// Like [`map_parallel`], but `progress` may be an `FnMut` that isn't
/// thread-safe: it is only ever called on the calling thread, about every
/// 50 ms, with the number of items finished so far (the last call has the
/// final count).
pub fn map_parallel_polled<T: Sync, R: Send>(
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
    mut progress: impl FnMut(usize),
) -> Vec<R> {
    run(items, |t| Some(work(t)), |_| {}, Some(&mut progress))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn order_is_kept_whatever_the_timing() {
        let items: Vec<u64> = (0..40).collect();
        let out = map_parallel(
            &items,
            |n| {
                // Early items take longest, so they finish last.
                std::thread::sleep(Duration::from_millis(40 - *n));
                n * 2
            },
            |_| {},
        );
        assert_eq!(out, items.iter().map(|n| n * 2).collect::<Vec<_>>());
    }

    #[test]
    fn filter_map_drops_nones_and_counts_progress() {
        let items: Vec<usize> = (0..25).collect();
        let max = AtomicUsize::new(0);
        let out = filter_map_parallel(
            &items,
            |n| (n % 2 == 0).then_some(*n),
            |d| {
                max.fetch_max(d, Ordering::SeqCst);
            },
        );
        assert_eq!(out, (0..25).filter(|n| n % 2 == 0).collect::<Vec<_>>());
        assert_eq!(max.load(Ordering::SeqCst), 25);
    }

    #[test]
    fn polled_progress_reaches_total_on_calling_thread() {
        let items: Vec<u64> = (0..30).collect();
        let caller = std::thread::current().id();
        let mut last = 0;
        let out = map_parallel_polled(
            &items,
            |n| {
                std::thread::sleep(Duration::from_millis(5));
                *n
            },
            |d| {
                assert_eq!(std::thread::current().id(), caller);
                assert!(d >= last);
                last = d;
            },
        );
        assert_eq!(out, items);
        assert_eq!(last, 30);
    }

    #[test]
    fn empty_input() {
        let items: Vec<u32> = vec![];
        assert!(map_parallel(&items, |n| *n, |_| {}).is_empty());
        assert!(map_parallel_polled(&items, |n| *n, |_| {}).is_empty());
    }
}
