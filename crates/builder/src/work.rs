//! Heavy work on the PC's cores. All of it shares one budget, so that jobs which run side by side,
//! or start smaller ones, never take more of the PC than one job would.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

/// Threads left alone, for the UI and the rest of the PC.
const SPARED_THREADS: usize = 2;

/// Threads that work at a time: `UNBOUND_SHADER_JOBS`, else all but two hardware threads.
pub fn threads() -> usize {
    static THREADS: OnceLock<usize> = OnceLock::new();
    *THREADS.get_or_init(|| {
        let chosen = std::env::var("UNBOUND_SHADER_JOBS").ok();
        let chosen = chosen.and_then(|n| n.parse().ok());
        chosen.unwrap_or_else(spare_threads).max(1)
    })
}

fn spare_threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get().saturating_sub(SPARED_THREADS))
}

/// `work` once one of the [`threads`] is free. It must not wait for another turn.
pub fn in_turn<R>(work: impl FnOnce() -> R) -> R {
    static FREE: OnceLock<Mutex<usize>> = OnceLock::new();
    static FREED: Condvar = Condvar::new();

    struct Turn(&'static Mutex<usize>);
    impl Drop for Turn {
        fn drop(&mut self) {
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
            FREED.notify_one();
        }
    }

    let free = FREE.get_or_init(|| Mutex::new(threads()));
    let count = free.lock().unwrap_or_else(PoisonError::into_inner);
    let mut count = FREED
        .wait_while(count, |free| *free == 0)
        .unwrap_or_else(PoisonError::into_inner);
    *count -= 1;
    drop(count);
    let _turn = Turn(free);
    work()
}

/// `work` done on each item, in the items' order, on up to `threads` low-priority threads. What is
/// heavy in it takes turns ([`in_turn`]).
pub fn map_on<T: Sync, R: Send>(
    threads: usize,
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let threads = threads.min(items.len());
    if threads <= 1 {
        return items.iter().map(work).collect();
    }
    let next = AtomicUsize::new(0);
    let mut done: Vec<(usize, R)> = std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    #[cfg(windows)]
                    shader_compiler::d3d::lower_thread_priority();
                    let mut done = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else {
                            return done;
                        };
                        done.push((i, work(item)));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
            .collect()
    });
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// [`map_on`] all [`threads`], each item a turn of its own.
pub fn map<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    map_on(threads(), items, |item| in_turn(|| work(item)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jobs_side_by_side_share_the_threads() {
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let jobs: Vec<usize> = (0..4).collect();
        let sums = map_on(4, &jobs, |job| {
            let items: Vec<usize> = (0..40).map(|i| job * 100 + i).collect();
            let done = map(&items, |i| {
                most.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_micros(200));
                now.fetch_sub(1, Ordering::SeqCst);
                *i
            });
            assert_eq!(done, items);
            done.len()
        });
        assert_eq!(sums, [40; 4]);
        assert!(most.into_inner() <= threads());
    }
}
