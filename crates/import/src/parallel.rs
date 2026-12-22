//! Spreading work over the PC's cores.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Threads left alone, for the UI and the rest of the PC.
const SPARED_THREADS: usize = 2;

/// `work` done on each item, in the items' order.
pub fn map<T: Sync, R: Send + Sync>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    map_on(cores.saturating_sub(SPARED_THREADS), items, work)
}

/// [`map`] on up to `threads` threads, for work that takes a lot of memory.
pub fn map_on<T: Sync, R: Send + Sync>(
    threads: usize,
    items: &[T],
    work: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let results: Vec<OnceLock<R>> = items.iter().map(|_| OnceLock::new()).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..threads.min(items.len()).max(1) {
            s.spawn(|| {
                while let Some(i) = Some(next.fetch_add(1, Ordering::Relaxed))
                    && let Some(item) = items.get(i)
                {
                    let _ = results[i].set(work(item));
                }
            });
        }
    });
    let results = results.into_iter();
    results
        .map(|r| r.into_inner().expect("every item done"))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn results_are_in_order() {
        let items: Vec<usize> = (0..100).collect();
        assert_eq!(
            super::map(&items, |i| i * 2),
            Vec::from_iter((0..100).map(|i| i * 2))
        );
        assert!(super::map(&items[..0], |i| *i).is_empty());
    }
}
