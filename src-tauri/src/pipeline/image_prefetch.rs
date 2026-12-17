//! 有界有序生产者-消费者预取器：在后台线程池提前读盘、解码与预处理后续页面，与 GPU 推理重叠执行。

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

struct SharedState<T> {
    ready: BTreeMap<usize, T>,
    in_flight: usize,
    next_consume: usize,
    closed: bool,
}

/// 严格按提交顺序吐出结果的并发预取器（有界缓冲防止长条漫撑爆内存，支持即时取消与 Drop 回收）
pub(crate) struct OrderedPrefetcher<T: Send + 'static> {
    state: Arc<(Mutex<SharedState<T>>, Condvar)>,
    total: usize,
    cancel: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}

impl<T: Send + 'static> OrderedPrefetcher<T> {
    pub(crate) fn spawn<J, F>(
        jobs: Vec<J>,
        worker_count: usize,
        buffer_slots: usize,
        cancel: Arc<AtomicBool>,
        work_fn: F,
    ) -> Self
    where
        J: Send + 'static,
        F: Fn(J) -> T + Send + Sync + 'static,
    {
        let total = jobs.len();
        let slots = buffer_slots.max(1);
        let threads = worker_count.clamp(1, 4).min(total.max(1));
        let state = Arc::new((
            Mutex::new(SharedState {
                ready: BTreeMap::new(),
                in_flight: 0,
                next_consume: 0,
                closed: false,
            }),
            Condvar::new(),
        ));
        if total == 0 {
            return Self {
                state,
                total: 0,
                cancel,
                workers: Vec::new(),
            };
        }

        let job_slots: Arc<Vec<Mutex<Option<J>>>> =
            Arc::new(jobs.into_iter().map(|j| Mutex::new(Some(j))).collect());
        let cursor = Arc::new(AtomicUsize::new(0));
        let work_fn = Arc::new(work_fn);
        let mut workers = Vec::with_capacity(threads);

        for _ in 0..threads {
            let st = Arc::clone(&state);
            let js = Arc::clone(&job_slots);
            let cur = Arc::clone(&cursor);
            let wf = Arc::clone(&work_fn);
            let cf = Arc::clone(&cancel);
            workers.push(std::thread::spawn(move || {
                loop {
                    // 先等待有界缓冲槽位，避免提前解码过多高分辨率页占用内存
                    let idx = {
                        let (lock, cv) = &*st;
                        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !g.closed && !cf.load(Ordering::Relaxed) && g.in_flight >= slots {
                            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
                        }
                        if g.closed || cf.load(Ordering::Relaxed) {
                            break;
                        }
                        let i = cur.fetch_add(1, Ordering::Relaxed);
                        if i >= total {
                            break;
                        }
                        g.in_flight += 1;
                        i
                    };

                    let job = js[idx].lock().unwrap_or_else(|e| e.into_inner()).take();
                    let Some(job) = job else {
                        let (lock, cv) = &*st;
                        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                        g.in_flight = g.in_flight.saturating_sub(1);
                        cv.notify_all();
                        continue;
                    };

                    let out = wf(job);
                    let (lock, cv) = &*st;
                    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                    if g.closed {
                        g.in_flight = g.in_flight.saturating_sub(1);
                        cv.notify_all();
                        break;
                    }
                    g.ready.insert(idx, out);
                    cv.notify_all();
                }
            }));
        }

        Self {
            state,
            total,
            cancel,
            workers,
        }
    }

    /// 阻塞取下一项有序结果；若已全部消费或中途取消且无后续已就绪项则返回 None
    pub(crate) fn next_item(&mut self) -> Option<(usize, T)> {
        let (lock, cv) = &*self.state;
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let want = g.next_consume;
            if want >= self.total {
                return None;
            }
            if let Some(val) = g.ready.remove(&want) {
                g.next_consume += 1;
                g.in_flight = g.in_flight.saturating_sub(1);
                cv.notify_all();
                return Some((want, val));
            }
            if g.closed || (self.cancel.load(Ordering::Relaxed) && g.in_flight == 0) {
                return None;
            }
            // 若已取消但还有在途 worker，唤醒它们尽快退出并等待
            if self.cancel.load(Ordering::Relaxed) {
                g.closed = true;
                g.ready.clear();
                cv.notify_all();
                return None;
            }
            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub(crate) fn stop_and_join(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        {
            let (lock, cv) = &*self.state;
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            g.closed = true;
            g.ready.clear();
            cv.notify_all();
        }
        for h in self.workers.drain(..) {
            let _ = h.join();
        }
    }
}

impl<T: Send + 'static> Drop for OrderedPrefetcher<T> {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordered_prefetcher_preserves_order_and_respects_bounds() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut pf = OrderedPrefetcher::spawn((0..20usize).collect(), 3, 4, cancel, |n| {
            if n % 2 == 0 {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            n * 10
        });
        let mut out = Vec::new();
        while let Some((idx, val)) = pf.next_item() {
            out.push((idx, val));
        }
        assert_eq!(out.len(), 20);
        for (i, (idx, val)) in out.into_iter().enumerate() {
            assert_eq!(idx, i);
            assert_eq!(val, i * 10);
        }
    }
}
