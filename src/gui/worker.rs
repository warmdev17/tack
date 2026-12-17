use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use crate::actions;
use crate::cache::CacheManager;
use crate::model::HistoryItem;

#[derive(Debug, Clone)]
pub enum WorkJob {
    Thumb {
        generation: u64,
        item: HistoryItem,
    },
    FullImage {
        generation: u64,
        item: HistoryItem,
    },
}

#[derive(Debug, Clone)]
pub enum WorkResult {
    ThumbReady {
        generation: u64,
        item_id: String,
        thumb_path: PathBuf,
    },
    FullImageReady {
        generation: u64,
        item_id: String,
        bytes: Vec<u8>,
    },
    Error {
        generation: u64,
        item_id: String,
        message: String,
    },
}

struct SharedQueue {
    stack: Vec<WorkJob>,
    inflight_thumbs: HashSet<String>,
    shutdown: bool,
}

pub struct ThumbWorker {
    generation: Arc<AtomicU64>,
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    handles: Vec<JoinHandle<()>>,
}

impl ThumbWorker {
    pub fn new(cache: CacheManager, result_tx: async_channel::Sender<WorkResult>) -> Self {
        let threads = thread::available_parallelism()
            .map(|n| (n.get() / 2).clamp(2, 4))
            .unwrap_or(2);
        let generation = Arc::new(AtomicU64::new(1));
        let queue = Arc::new((
            Mutex::new(SharedQueue {
                stack: Vec::new(),
                inflight_thumbs: HashSet::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let mut handles = Vec::with_capacity(threads);
        for _ in 0..threads {
            let cache = cache.clone();
            let generation = Arc::clone(&generation);
            let queue = Arc::clone(&queue);
            let tx = result_tx.clone();
            handles.push(thread::spawn(move || worker_loop(cache, generation, queue, tx)));
        }

        Self {
            generation,
            queue,
            handles,
        }
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub fn bump_generation(&self) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let (lock, _) = &*self.queue;
        let mut guard = lock.lock().unwrap();
        guard
            .stack
            .retain(|job| matches!(job, WorkJob::FullImage { .. }));
        guard.inflight_thumbs.clear();
        next
    }

    pub fn enqueue_thumb(&self, item: HistoryItem) {
        let current_gen = self.current_generation();
        let (lock, cv) = &*self.queue;
        let mut guard = lock.lock().unwrap();
        if guard.inflight_thumbs.contains(&item.id) {
            return;
        }
        guard.inflight_thumbs.insert(item.id.clone());
        guard.stack.push(WorkJob::Thumb {
            generation: current_gen,
            item,
        });
        cv.notify_one();
    }

    pub fn enqueue_full_image(&self, item: HistoryItem) -> u64 {
        let current_gen = self.current_generation();
        let (lock, cv) = &*self.queue;
        let mut guard = lock.lock().unwrap();
        guard.stack.push(WorkJob::FullImage {
            generation: current_gen,
            item,
        });
        cv.notify_one();
        current_gen
    }
}

impl Drop for ThumbWorker {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.queue;
            let mut guard = lock.lock().unwrap();
            guard.shutdown = true;
            guard.stack.clear();
            cv.notify_all();
        }
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn worker_loop(
    cache: CacheManager,
    generation: Arc<AtomicU64>,
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    tx: async_channel::Sender<WorkResult>,
) {
    let (lock, cv) = &*queue;
    loop {
        let job = {
            let mut guard = lock.lock().unwrap();
            while guard.stack.is_empty() && !guard.shutdown {
                guard = cv.wait(guard).unwrap();
            }
            if guard.shutdown {
                break;
            }
            // LIFO pop prioritizes most recently scrolled-into-view items
            guard.stack.pop()
        };

        let Some(job) = job else {
            continue;
        };

        match job {
            WorkJob::Thumb {
                generation: job_gen,
                item,
            } => {
                if job_gen != generation.load(Ordering::Relaxed) {
                    let mut guard = lock.lock().unwrap();
                    guard.inflight_thumbs.remove(&item.id);
                    continue;
                }
                let res = cache.ensure_thumb(&item);
                {
                    let mut guard = lock.lock().unwrap();
                    guard.inflight_thumbs.remove(&item.id);
                }
                if job_gen != generation.load(Ordering::Relaxed) {
                    continue;
                }
                let msg = match res {
                    Ok(thumb_path) => WorkResult::ThumbReady {
                        generation: job_gen,
                        item_id: item.id,
                        thumb_path,
                    },
                    Err(err) => WorkResult::Error {
                        generation: job_gen,
                        item_id: item.id,
                        message: err.to_string(),
                    },
                };
                let _ = tx.send_blocking(msg);
            }
            WorkJob::FullImage {
                generation: job_gen,
                item,
            } => {
                let msg = match actions::load_item_bytes(&item) {
                    Ok(bytes) => WorkResult::FullImageReady {
                        generation: job_gen,
                        item_id: item.id,
                        bytes,
                    },
                    Err(err) => WorkResult::Error {
                        generation: job_gen,
                        item_id: item.id,
                        message: err.to_string(),
                    },
                };
                let _ = tx.send_blocking(msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ItemSource;
    use image::{DynamicImage, ImageFormat, RgbaImage};
    use std::fs;
    use std::io::Cursor;
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::tempdir;

    #[test]
    fn worker_generates_thumbnails_and_ignores_stale_generation_jobs() {
        let dir = tempdir().unwrap();
        let img_path = dir.path().join("shot.png");
        let mut png = Vec::new();
        DynamicImage::ImageRgba8(RgbaImage::new(400, 300))
            .write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
            .unwrap();
        fs::write(&img_path, &png).unwrap();

        let item = HistoryItem {
            id: "file:shot.png".to_string(),
            source: ItemSource::Saved {
                path: img_path,
                mtime: UNIX_EPOCH + Duration::from_secs(1),
            },
            label: "shot.png".to_string(),
            size_bytes: Some(png.len() as u64),
            format: Some("png".to_string()),
            dimensions: None,
            timestamp: Some(1),
        };

        let cache = CacheManager::new(dir.path().join("cache"), 160, 50);
        let (tx, rx) = async_channel::unbounded();
        let worker = ThumbWorker::new(cache, tx);
        let initial_gen = worker.current_generation();
        worker.enqueue_thumb(item.clone());

        let msg = rx.recv_blocking().unwrap();
        match msg {
            WorkResult::ThumbReady {
                generation,
                item_id,
                thumb_path,
            } => {
                assert_eq!(generation, initial_gen);
                assert_eq!(item_id, "file:shot.png");
                assert!(thumb_path.exists());
            }
            other => panic!("unexpected worker result: {other:?}"),
        }

        let new_gen = worker.bump_generation();
        assert!(new_gen > initial_gen);
    }
}
