use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};

use crate::actions;
use crate::cache::CacheManager;
use crate::model::HistoryItem;

#[derive(Debug, Clone)]
pub enum WorkJob {
    Thumb {
        generation: u64,
        position: usize,
        item: HistoryItem,
    },
    FullImage {
        generation: u64,
        item: HistoryItem,
    },
}

#[derive(Debug, Clone)]
pub enum WorkResult {
    ThumbPixels {
        generation: u64,
        item_id: String,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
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
    jobs: Vec<WorkJob>,
    inflight_thumbs: HashSet<String>,
    shutdown: bool,
}

pub struct ThumbWorker {
    generation: Arc<AtomicU64>,
    anchor: Arc<AtomicUsize>,
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    handles: Vec<JoinHandle<()>>,
}

impl ThumbWorker {
    pub fn new(cache: CacheManager, result_tx: async_channel::Sender<WorkResult>) -> Self {
        let threads = thread::available_parallelism()
            .map(|n| (n.get() / 2).clamp(2, 4))
            .unwrap_or(2);
        let generation = Arc::new(AtomicU64::new(1));
        let anchor = Arc::new(AtomicUsize::new(0));
        let queue = Arc::new((
            Mutex::new(SharedQueue {
                jobs: Vec::new(),
                inflight_thumbs: HashSet::new(),
                shutdown: false,
            }),
            Condvar::new(),
        ));

        let mut handles = Vec::with_capacity(threads);
        for _ in 0..threads {
            let cache = cache.clone();
            let generation = Arc::clone(&generation);
            let anchor = Arc::clone(&anchor);
            let queue = Arc::clone(&queue);
            let tx = result_tx.clone();
            handles.push(thread::spawn(move || {
                worker_loop(cache, generation, anchor, queue, tx)
            }));
        }

        Self {
            generation,
            anchor,
            queue,
            handles,
        }
    }

    pub fn current_generation(&self) -> u64 {
        self.generation.load(Ordering::Relaxed)
    }

    pub fn set_anchor(&self, pos: usize) {
        self.anchor.store(pos, Ordering::Relaxed);
    }

    pub fn bump_generation(&self) -> u64 {
        let next = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let (lock, _) = &*self.queue;
        let mut guard = lock.lock().unwrap();
        guard
            .jobs
            .retain(|job| matches!(job, WorkJob::FullImage { .. }));
        guard.inflight_thumbs.clear();
        next
    }

    pub fn enqueue_thumb(&self, position: usize, item: HistoryItem) {
        let current_gen = self.current_generation();
        let (lock, cv) = &*self.queue;
        let mut guard = lock.lock().unwrap();
        if guard.inflight_thumbs.contains(&item.id) {
            return;
        }
        guard.inflight_thumbs.insert(item.id.clone());
        guard.jobs.push(WorkJob::Thumb {
            generation: current_gen,
            position,
            item,
        });
        cv.notify_one();
    }

    pub fn cancel_thumb(&self, item_id: &str) {
        let (lock, _) = &*self.queue;
        let mut guard = lock.lock().unwrap();
        let before = guard.jobs.len();
        guard.jobs.retain(|job| {
            !matches!(job, WorkJob::Thumb { item, .. } if item.id == item_id)
        });
        if guard.jobs.len() < before {
            guard.inflight_thumbs.remove(item_id);
        }
    }

    pub fn enqueue_full_image(&self, item: HistoryItem) -> u64 {
        let current_gen = self.current_generation();
        let (lock, cv) = &*self.queue;
        let mut guard = lock.lock().unwrap();
        guard.jobs.push(WorkJob::FullImage {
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
            guard.jobs.clear();
            cv.notify_all();
        }
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn pop_next_job(jobs: &mut Vec<WorkJob>, anchor: usize) -> Option<WorkJob> {
    if jobs.is_empty() {
        return None;
    }
    if let Some(full_idx) = jobs
        .iter()
        .rposition(|j| matches!(j, WorkJob::FullImage { .. }))
    {
        return Some(jobs.swap_remove(full_idx));
    }

    let mut best_idx = 0;
    let mut best_key = (usize::MAX, usize::MAX);
    for (idx, job) in jobs.iter().enumerate() {
        if let WorkJob::Thumb { position, .. } = job {
            let key = (position.abs_diff(anchor), *position);
            if key < best_key {
                best_key = key;
                best_idx = idx;
            }
        }
    }
    Some(jobs.swap_remove(best_idx))
}

fn worker_loop(
    cache: CacheManager,
    generation: Arc<AtomicU64>,
    anchor: Arc<AtomicUsize>,
    queue: Arc<(Mutex<SharedQueue>, Condvar)>,
    tx: async_channel::Sender<WorkResult>,
) {
    let (lock, cv) = &*queue;
    loop {
        let job = {
            let mut guard = lock.lock().unwrap();
            while guard.jobs.is_empty() && !guard.shutdown {
                guard = cv.wait(guard).unwrap();
            }
            if guard.shutdown {
                break;
            }
            let current_anchor = anchor.load(Ordering::Relaxed);
            pop_next_job(&mut guard.jobs, current_anchor)
        };

        let Some(job) = job else {
            continue;
        };

        match job {
            WorkJob::Thumb {
                generation: job_gen,
                item,
                ..
            } => {
                if job_gen != generation.load(Ordering::Relaxed) {
                    let mut guard = lock.lock().unwrap();
                    guard.inflight_thumbs.remove(&item.id);
                    continue;
                }
                let res = cache.load_or_generate_thumb_rgba(&item);
                {
                    let mut guard = lock.lock().unwrap();
                    guard.inflight_thumbs.remove(&item.id);
                }
                if job_gen != generation.load(Ordering::Relaxed) {
                    continue;
                }
                let msg = match res {
                    Ok(thumb) => WorkResult::ThumbPixels {
                        generation: job_gen,
                        item_id: item.id,
                        width: thumb.width,
                        height: thumb.height,
                        rgba: thumb.rgba,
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
    use std::path::PathBuf;
    use std::time::{Duration, UNIX_EPOCH};
    use tempfile::tempdir;

    fn dummy_item(id: &str) -> HistoryItem {
        HistoryItem {
            id: id.to_string(),
            source: ItemSource::Clipboard {
                cliphist_id: Some(1),
                live_mime: None,
            },
            label: id.to_string(),
            size_bytes: Some(10),
            format: Some("png".to_string()),
            dimensions: Some((10, 10)),
            timestamp: None,
            also_in_clipboard: None,
            duration_secs: None,
        }
    }

    #[test]
    fn pop_next_job_prioritizes_full_image_then_nearest_to_anchor() {
        let mut jobs = vec![
            WorkJob::Thumb {
                generation: 1,
                position: 200,
                item: dummy_item("clip:200"),
            },
            WorkJob::Thumb {
                generation: 1,
                position: 50,
                item: dummy_item("clip:50"),
            },
            WorkJob::Thumb {
                generation: 1,
                position: 2,
                item: dummy_item("clip:2"),
            },
            WorkJob::FullImage {
                generation: 1,
                item: dummy_item("clip:full"),
            },
        ];

        assert!(matches!(
            pop_next_job(&mut jobs, 0),
            Some(WorkJob::FullImage { .. })
        ));
        assert!(matches!(
            pop_next_job(&mut jobs, 0),
            Some(WorkJob::Thumb { position: 2, .. })
        ));
        assert!(matches!(
            pop_next_job(&mut jobs, 0),
            Some(WorkJob::Thumb { position: 50, .. })
        ));
        assert!(matches!(
            pop_next_job(&mut jobs, 0),
            Some(WorkJob::Thumb { position: 200, .. })
        ));
    }

    #[test]
    fn worker_generates_rgba_thumbnails_and_supports_cancel_and_generation_bump() {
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
            also_in_clipboard: None,
            duration_secs: None,
        };

        let cache = CacheManager::new(dir.path().join("cache"), 160, 50);
        let (tx, rx) = async_channel::unbounded();
        let worker = ThumbWorker::new(cache, tx);
        let initial_gen = worker.current_generation();
        worker.set_anchor(0);
        worker.enqueue_thumb(0, item);

        let msg = rx.recv_blocking().unwrap();
        match msg {
            WorkResult::ThumbPixels {
                generation,
                item_id,
                width,
                height,
                rgba,
            } => {
                assert_eq!(generation, initial_gen);
                assert_eq!(item_id, "file:shot.png");
                assert_eq!((width, height), (160, 120));
                assert_eq!(rgba.len(), (160 * 120 * 4) as usize);
            }
            other => panic!("unexpected worker result: {other:?}"),
        }

        // Cancel removes pending item cleanly
        let pending = HistoryItem {
            id: "file:other.png".to_string(),
            source: ItemSource::Saved {
                path: PathBuf::from("/nonexistent/other.png"),
                mtime: UNIX_EPOCH,
            },
            label: "other.png".to_string(),
            size_bytes: None,
            format: None,
            dimensions: None,
            timestamp: None,
            also_in_clipboard: None,
            duration_secs: None,
        };
        let new_gen = worker.bump_generation();
        assert!(new_gen > initial_gen);
        worker.enqueue_thumb(5, pending);
        worker.cancel_thumb("file:other.png");
    }
}
