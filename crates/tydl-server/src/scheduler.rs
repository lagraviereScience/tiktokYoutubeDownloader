//! Centralized global concurrency scheduler for downloads and video encodings.
//!
//! Enforces strict, process-wide limits across all users and jobs:
//! - Download pool (`MAX_PARALLEL_DOWNLOADS`, default 10)
//! - GPU encoding pool (`MAX_PARALLEL_GPU_ENCODINGS`, default 4)
//! - CPU encoding pool (`MAX_PARALLEL_CPU_ENCODINGS`, default 3)
//!
//! Permits and queue counters are owned by RAII guards so slots are always released
//! on success, failure, timeout, cancellation, or future drop.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

/// Which encoding pool granted an [`EncoderPermit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderSlotKind {
    Gpu,
    Cpu,
}

/// Snapshot of configured limits and live utilization for observability and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchedulerSnapshot {
    pub max_downloads: usize,
    pub active_downloads: usize,
    pub waiting_downloads: usize,
    pub max_gpu: usize,
    pub active_gpu: usize,
    pub max_cpu: usize,
    pub active_cpu: usize,
    pub waiting_encodes: usize,
}

struct SchedulerInner {
    download_sem: Arc<Semaphore>,
    gpu_sem: Arc<Semaphore>,
    cpu_sem: Arc<Semaphore>,
    media_io_sem: Arc<Semaphore>,
    max_downloads: usize,
    max_gpu: usize,
    max_cpu: usize,
    active_downloads: AtomicUsize,
    waiting_downloads: AtomicUsize,
    active_gpu: AtomicUsize,
    active_cpu: AtomicUsize,
    waiting_encodes: AtomicUsize,
}

/// Shared handle to the global download and encoding pools.
#[derive(Clone)]
pub struct Scheduler {
    inner: Arc<SchedulerInner>,
}

impl Scheduler {
    /// Construct a new scheduler with process-wide limits.
    #[must_use]
    pub fn new(max_downloads: usize, max_gpu: usize, max_cpu: usize) -> Self {
        let max_downloads = max_downloads.max(1);
        let max_gpu = max_gpu.max(1);
        let max_cpu = max_cpu.max(1);

        Self {
            inner: Arc::new(SchedulerInner {
                download_sem: Arc::new(Semaphore::new(max_downloads)),
                gpu_sem: Arc::new(Semaphore::new(max_gpu)),
                cpu_sem: Arc::new(Semaphore::new(max_cpu)),
                // Bounds burst ffprobe / stream-copy remux fan-out without holding GPU/CPU encode slots.
                media_io_sem: Arc::new(Semaphore::new(4)),
                max_downloads,
                max_gpu,
                max_cpu,
                active_downloads: AtomicUsize::new(0),
                waiting_downloads: AtomicUsize::new(0),
                active_gpu: AtomicUsize::new(0),
                active_cpu: AtomicUsize::new(0),
                waiting_encodes: AtomicUsize::new(0),
            }),
        }
    }

    /// Return current limits and live active/waiting counts.
    #[must_use]
    pub fn snapshot(&self) -> SchedulerSnapshot {
        SchedulerSnapshot {
            max_downloads: self.inner.max_downloads,
            active_downloads: self.inner.active_downloads.load(Ordering::SeqCst),
            waiting_downloads: self.inner.waiting_downloads.load(Ordering::SeqCst),
            max_gpu: self.inner.max_gpu,
            active_gpu: self.inner.active_gpu.load(Ordering::SeqCst),
            max_cpu: self.inner.max_cpu,
            active_cpu: self.inner.active_cpu.load(Ordering::SeqCst),
            waiting_encodes: self.inner.waiting_encodes.load(Ordering::SeqCst),
        }
    }

    /// Acquire a lightweight media-IO slot for `ffprobe` or stream-copy remuxing.
    pub async fn acquire_media_io(
        &self,
        cancel: &CancellationToken,
    ) -> Result<OwnedSemaphorePermit, String> {
        if cancel.is_cancelled() {
            return Err("Cancelled".to_owned());
        }
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err("Cancelled".to_owned()),
            res = self.inner.media_io_sem.clone().acquire_owned() => {
                res.map_err(|_| "Media IO pool is shutting down.".to_owned())
            }
        }
    }

    /// Acquire a global download slot, queuing if all slots are busy.
    pub async fn acquire_download(
        &self,
        cancel: &CancellationToken,
    ) -> Result<DownloadPermit, String> {
        if cancel.is_cancelled() {
            return Err("Cancelled".to_owned());
        }

        if let Ok(permit) = self.inner.download_sem.clone().try_acquire_owned() {
            return Ok(self.register_download_permit(permit, "acquired download slot"));
        }

        let wait_guard = WaitGuard::new(&self.inner, WaitKind::Download);
        tracing::info!(
            active_downloads = self.inner.active_downloads.load(Ordering::SeqCst),
            max_downloads = self.inner.max_downloads,
            waiting_downloads = self.inner.waiting_downloads.load(Ordering::SeqCst),
            "download queued waiting for global slot"
        );

        let permit = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("Cancelled".to_owned()),
            res = self.inner.download_sem.clone().acquire_owned() => {
                res.map_err(|_| "Download queue is shutting down.".to_owned())?
            }
        };

        drop(wait_guard);
        Ok(self.register_download_permit(permit, "acquired queued download slot"))
    }

    /// Acquire an encoding slot.
    ///
    /// When `prefer_gpu` is `true`, prioritizes the GPU pool; if all GPU slots are busy,
    /// spills over to an immediately available CPU slot. If both pools are full, queues
    /// and takes whichever slot opens first (preferring GPU if both become free together).
    pub async fn acquire_encoder(
        &self,
        prefer_gpu: bool,
        cancel: &CancellationToken,
    ) -> Result<EncoderPermit, String> {
        if cancel.is_cancelled() {
            return Err("Cancelled".to_owned());
        }
        if !prefer_gpu {
            return self
                .acquire_cpu_only(
                    cancel,
                    "acquired CPU encoding slot",
                    "encoding queued waiting for CPU slot",
                )
                .await;
        }
        self.acquire_gpu_or_cpu(cancel).await
    }

    async fn acquire_gpu_or_cpu(&self, cancel: &CancellationToken) -> Result<EncoderPermit, String> {
        if let Ok(permit) = self.inner.gpu_sem.clone().try_acquire_owned() {
            return Ok(self.register_gpu_permit(permit, "acquired GPU encoding slot"));
        }
        if let Ok(permit) = self.inner.cpu_sem.clone().try_acquire_owned() {
            return Ok(self.register_cpu_permit(
                permit,
                "GPU encoding pool full; scheduled encoding on CPU slot",
            ));
        }

        let wait_guard = WaitGuard::new(&self.inner, WaitKind::Encode);
        tracing::info!(
            active_gpu = self.inner.active_gpu.load(Ordering::SeqCst),
            max_gpu = self.inner.max_gpu,
            active_cpu = self.inner.active_cpu.load(Ordering::SeqCst),
            max_cpu = self.inner.max_cpu,
            waiting_encodes = self.inner.waiting_encodes.load(Ordering::SeqCst),
            "encoding queued waiting for GPU or CPU slot"
        );

        let acquired = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("Cancelled".to_owned()),
            res = self.inner.gpu_sem.clone().acquire_owned() => {
                let p = res.map_err(|_| "Encoder pool is shutting down.".to_owned())?;
                EncoderAcquisition::Gpu(p)
            }
            res = self.inner.cpu_sem.clone().acquire_owned() => {
                let p = res.map_err(|_| "Encoder pool is shutting down.".to_owned())?;
                EncoderAcquisition::Cpu(p)
            }
        };

        drop(wait_guard);
        Ok(match acquired {
            EncoderAcquisition::Gpu(p) => {
                self.register_gpu_permit(p, "acquired queued GPU encoding slot")
            }
            EncoderAcquisition::Cpu(p) => {
                self.register_cpu_permit(p, "acquired queued CPU encoding slot (GPU busy)")
            }
        })
    }

    /// Consume and immediately release a GPU [`EncoderPermit`], then acquire a CPU fallback slot.
    ///
    /// Taking ownership of `gpu_permit` enforces at compile time that a GPU slot can never
    /// be held simultaneously while waiting for or executing a CPU fallback encode.
    pub async fn transition_to_cpu_fallback(
        &self,
        gpu_permit: EncoderPermit,
        cancel: &CancellationToken,
    ) -> Result<EncoderPermit, String> {
        drop(gpu_permit);
        let snap = self.snapshot();
        tracing::warn!(
            active_gpu = snap.active_gpu,
            max_gpu = snap.max_gpu,
            active_cpu = snap.active_cpu,
            max_cpu = snap.max_cpu,
            waiting_encodes = snap.waiting_encodes,
            "GPU encoding failed; released GPU slot and requesting CPU fallback slot"
        );
        self.acquire_cpu_only(
            cancel,
            "acquired CPU fallback encoding slot",
            "GPU fallback queued waiting for CPU slot",
        )
        .await
    }

    /// Consume and release an existing permit (e.g., GPU pass 1 overshoot), then acquire a CPU slot.
    pub async fn transition_to_cpu_retry(
        &self,
        permit: EncoderPermit,
        cancel: &CancellationToken,
    ) -> Result<EncoderPermit, String> {
        drop(permit);
        self.acquire_cpu(cancel).await
    }

    /// Acquire a CPU encoding slot directly (never uses GPU pool).
    pub async fn acquire_cpu(&self, cancel: &CancellationToken) -> Result<EncoderPermit, String> {
        self.acquire_cpu_only(
            cancel,
            "acquired CPU encoding slot",
            "encoding queued waiting for CPU slot",
        )
        .await
    }

    async fn acquire_cpu_only(
        &self,
        cancel: &CancellationToken,
        acquired_msg: &'static str,
        queued_msg: &'static str,
    ) -> Result<EncoderPermit, String> {
        if cancel.is_cancelled() {
            return Err("Cancelled".to_owned());
        }

        if let Ok(permit) = self.inner.cpu_sem.clone().try_acquire_owned() {
            return Ok(self.register_cpu_permit(permit, acquired_msg));
        }

        let wait_guard = WaitGuard::new(&self.inner, WaitKind::Encode);
        tracing::info!(
            active_cpu = self.inner.active_cpu.load(Ordering::SeqCst),
            max_cpu = self.inner.max_cpu,
            waiting_encodes = self.inner.waiting_encodes.load(Ordering::SeqCst),
            "{queued_msg}"
        );

        let permit = tokio::select! {
            biased;
            _ = cancel.cancelled() => return Err("Cancelled".to_owned()),
            res = self.inner.cpu_sem.clone().acquire_owned() => {
                res.map_err(|_| "CPU encoder pool is shutting down.".to_owned())?
            }
        };

        drop(wait_guard);
        Ok(self.register_cpu_permit(permit, acquired_msg))
    }

    fn register_download_permit(
        &self,
        permit: OwnedSemaphorePermit,
        msg: &'static str,
    ) -> DownloadPermit {
        let active = self.inner.active_downloads.fetch_add(1, Ordering::SeqCst) + 1;
        let guard = DownloadPermit {
            _permit: permit,
            inner: self.inner.clone(),
        };
        tracing::info!(
            active_downloads = active,
            max_downloads = self.inner.max_downloads,
            waiting_downloads = self.inner.waiting_downloads.load(Ordering::SeqCst),
            "{msg}"
        );
        guard
    }

    fn register_gpu_permit(
        &self,
        permit: OwnedSemaphorePermit,
        msg: &'static str,
    ) -> EncoderPermit {
        let active = self.inner.active_gpu.fetch_add(1, Ordering::SeqCst) + 1;
        let guard = EncoderPermit::Gpu(EncoderSlotGuard {
            _permit: permit,
            kind: EncoderSlotKind::Gpu,
            inner: self.inner.clone(),
        });
        tracing::info!(
            active_gpu = active,
            max_gpu = self.inner.max_gpu,
            active_cpu = self.inner.active_cpu.load(Ordering::SeqCst),
            max_cpu = self.inner.max_cpu,
            waiting_encodes = self.inner.waiting_encodes.load(Ordering::SeqCst),
            "{msg}"
        );
        guard
    }

    fn register_cpu_permit(
        &self,
        permit: OwnedSemaphorePermit,
        msg: &'static str,
    ) -> EncoderPermit {
        let active = self.inner.active_cpu.fetch_add(1, Ordering::SeqCst) + 1;
        let guard = EncoderPermit::Cpu(EncoderSlotGuard {
            _permit: permit,
            kind: EncoderSlotKind::Cpu,
            inner: self.inner.clone(),
        });
        tracing::info!(
            active_gpu = self.inner.active_gpu.load(Ordering::SeqCst),
            max_gpu = self.inner.max_gpu,
            active_cpu = active,
            max_cpu = self.inner.max_cpu,
            waiting_encodes = self.inner.waiting_encodes.load(Ordering::SeqCst),
            "{msg}"
        );
        guard
    }
}

enum EncoderAcquisition {
    Gpu(OwnedSemaphorePermit),
    Cpu(OwnedSemaphorePermit),
}

enum WaitKind {
    Download,
    Encode,
}

struct WaitGuard {
    inner: Arc<SchedulerInner>,
    kind: WaitKind,
}

impl WaitGuard {
    fn new(inner: &Arc<SchedulerInner>, kind: WaitKind) -> Self {
        match kind {
            WaitKind::Download => {
                inner.waiting_downloads.fetch_add(1, Ordering::SeqCst);
            }
            WaitKind::Encode => {
                inner.waiting_encodes.fetch_add(1, Ordering::SeqCst);
            }
        }
        Self {
            inner: inner.clone(),
            kind,
        }
    }
}

impl Drop for WaitGuard {
    fn drop(&mut self) {
        match self.kind {
            WaitKind::Download => {
                self.inner.waiting_downloads.fetch_sub(1, Ordering::SeqCst);
            }
            WaitKind::Encode => {
                self.inner.waiting_encodes.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
}

/// RAII permit holding one global download slot.
pub struct DownloadPermit {
    _permit: OwnedSemaphorePermit,
    inner: Arc<SchedulerInner>,
}

impl Drop for DownloadPermit {
    fn drop(&mut self) {
        self.inner.active_downloads.fetch_sub(1, Ordering::SeqCst);
    }
}

/// RAII permit holding either one GPU or one CPU encoding slot.
pub enum EncoderPermit {
    Gpu(EncoderSlotGuard),
    Cpu(EncoderSlotGuard),
}

impl EncoderPermit {
    /// Return whether this permit was granted by the GPU pool.
    #[must_use]
    pub fn is_gpu(&self) -> bool {
        matches!(self, Self::Gpu(_))
    }

    /// Return the pool kind that granted this permit.
    #[must_use]
    pub fn kind(&self) -> EncoderSlotKind {
        match self {
            Self::Gpu(_) => EncoderSlotKind::Gpu,
            Self::Cpu(_) => EncoderSlotKind::Cpu,
        }
    }
}

/// Inner RAII guard decrementing the matching active encoding counter on drop.
pub struct EncoderSlotGuard {
    _permit: OwnedSemaphorePermit,
    kind: EncoderSlotKind,
    inner: Arc<SchedulerInner>,
}

impl Drop for EncoderSlotGuard {
    fn drop(&mut self) {
        match self.kind {
            EncoderSlotKind::Gpu => {
                self.inner.active_gpu.fetch_sub(1, Ordering::SeqCst);
            }
            EncoderSlotKind::Cpu => {
                self.inner.active_cpu.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::sync::watch;

    async fn wait_until<F: Fn() -> bool>(cond: F) {
        for _ in 0..200 {
            if cond() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("timed out waiting for scheduler condition");
    }

    #[tokio::test]
    async fn enforces_global_download_limit_of_ten_and_queues_eleventh() {
        let scheduler = Scheduler::new(10, 4, 3);
        let cancel = CancellationToken::new();
        let (release_tx, release_rx) = watch::channel(false);
        let (one_tx, one_rx) = watch::channel(false);
        let peak = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));

        let mut handles = Vec::new();
        for i in 0..10 {
            let s = scheduler.clone();
            let c = cancel.clone();
            let mut rx = if i == 0 {
                one_rx.clone()
            } else {
                release_rx.clone()
            };
            let p = peak.clone();
            let a = active.clone();
            handles.push(tokio::spawn(async move {
                let _permit = s.acquire_download(&c).await.expect("slot 1..=10 available");
                let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
                p.fetch_max(cur, Ordering::SeqCst);
                while !*rx.borrow() {
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
                a.fetch_sub(1, Ordering::SeqCst);
            }));
        }

        wait_until(|| scheduler.snapshot().active_downloads == 10).await;

        let eleventh_started = Arc::new(AtomicUsize::new(0));
        let s11 = scheduler.clone();
        let c11 = cancel.clone();
        let flag11 = eleventh_started.clone();
        let h11 = tokio::spawn(async move {
            let _permit = s11.acquire_download(&c11).await.expect("11th completes");
            flag11.store(1, Ordering::SeqCst);
        });

        wait_until(|| scheduler.snapshot().waiting_downloads == 1).await;
        assert_eq!(eleventh_started.load(Ordering::SeqCst), 0);

        let _ = one_tx.send(true);
        h11.await.expect("11th task finished");
        assert_eq!(eleventh_started.load(Ordering::SeqCst), 1);

        let _ = release_tx.send(true);
        for h in handles {
            h.await.expect("download worker panicked");
        }

        assert_eq!(peak.load(Ordering::SeqCst), 10);
        let final_snap = scheduler.snapshot();
        assert_eq!(final_snap.active_downloads, 0);
        assert_eq!(final_snap.waiting_downloads, 0);
    }

    #[tokio::test]
    async fn enforces_gpu_four_cpu_three_and_combined_seven() {
        let scheduler = Scheduler::new(10, 4, 3);
        let cancel = CancellationToken::new();

        let mut held = Vec::new();
        for i in 0..4 {
            let p = scheduler
                .acquire_encoder(true, &cancel)
                .await
                .expect("gpu slot available");
            assert_eq!(p.kind(), EncoderSlotKind::Gpu, "slot {i} should be GPU");
            held.push(p);
        }
        assert_eq!(scheduler.snapshot().active_gpu, 4);
        assert_eq!(scheduler.snapshot().active_cpu, 0);

        for i in 4..7 {
            let p = scheduler
                .acquire_encoder(true, &cancel)
                .await
                .expect("cpu overflow slot available");
            assert_eq!(p.kind(), EncoderSlotKind::Cpu, "slot {i} should spill to CPU");
            held.push(p);
        }
        let snap = scheduler.snapshot();
        assert_eq!(snap.active_gpu, 4);
        assert_eq!(snap.active_cpu, 3);

        let s8 = scheduler.clone();
        let c8 = cancel.clone();
        let h8 = tokio::spawn(async move {
            let p = s8.acquire_encoder(true, &c8).await.expect("8th finishes");
            p.kind()
        });

        wait_until(|| scheduler.snapshot().waiting_encodes == 1).await;

        // Dropping one GPU slot wakes the 8th task with a GPU permit.
        held.remove(0);
        assert_eq!(h8.await.expect("8th task ok"), EncoderSlotKind::Gpu);

        drop(held);
        let end = scheduler.snapshot();
        assert_eq!(end.active_gpu, 0);
        assert_eq!(end.active_cpu, 0);
        assert_eq!(end.waiting_encodes, 0);
    }

    #[tokio::test]
    async fn transition_to_cpu_fallback_releases_gpu_and_respects_cpu_cap() {
        let scheduler = Scheduler::new(10, 4, 3);
        let cancel = CancellationToken::new();

        let mut cpu_held = Vec::new();
        for _ in 0..3 {
            cpu_held.push(scheduler.acquire_cpu(&cancel).await.unwrap());
        }
        assert_eq!(scheduler.snapshot().active_cpu, 3);

        let gpu_permit = scheduler.acquire_encoder(true, &cancel).await.unwrap();
        assert!(gpu_permit.is_gpu());
        assert_eq!(scheduler.snapshot().active_gpu, 1);

        let fallback_done = Arc::new(AtomicUsize::new(0));
        let fb_flag = fallback_done.clone();
        let s_fb = scheduler.clone();
        let c_fb = cancel.clone();
        let fb_task = tokio::spawn(async move {
            let cpu = s_fb
                .transition_to_cpu_fallback(gpu_permit, &c_fb)
                .await
                .expect("fallback acquires cpu after release");
            assert_eq!(cpu.kind(), EncoderSlotKind::Cpu);
            fb_flag.store(1, Ordering::SeqCst);
        });

        wait_until(|| scheduler.snapshot().waiting_encodes == 1).await;
        assert_eq!(fallback_done.load(Ordering::SeqCst), 0);
        assert_eq!(scheduler.snapshot().active_gpu, 0);
        assert_eq!(scheduler.snapshot().active_cpu, 3);

        cpu_held.pop();
        fb_task.await.expect("fallback completes");
        assert_eq!(fallback_done.load(Ordering::SeqCst), 1);

        drop(cpu_held);
        let end = scheduler.snapshot();
        assert_eq!(end.active_cpu, 0);
        assert_eq!(end.active_gpu, 0);
        assert_eq!(end.waiting_encodes, 0);
    }

    #[tokio::test]
    async fn cancellation_and_timeout_drop_release_queued_waiters() {
        let scheduler = Scheduler::new(1, 1, 1);
        let active_cancel = CancellationToken::new();
        let wait_cancel = CancellationToken::new();

        let d1 = scheduler.acquire_download(&active_cancel).await.unwrap();
        let s_wait = scheduler.clone();
        let wc = wait_cancel.clone();
        let dl_waiter = tokio::spawn(async move { s_wait.acquire_download(&wc).await });
        wait_until(|| scheduler.snapshot().waiting_downloads == 1).await;
        wait_cancel.cancel();
        assert!(matches!(dl_waiter.await.unwrap(), Err(ref e) if e == "Cancelled"));
        assert_eq!(scheduler.snapshot().waiting_downloads, 0);
        drop(d1);

        // Cancel a queued encode waiter spanning both GPU & CPU branches.
        let g1 = scheduler.acquire_encoder(true, &active_cancel).await.unwrap();
        let c1 = scheduler.acquire_encoder(true, &active_cancel).await.unwrap();
        let enc_cancel = CancellationToken::new();
        let s_enc = scheduler.clone();
        let ec = enc_cancel.clone();
        let enc_waiter = tokio::spawn(async move { s_enc.acquire_encoder(true, &ec).await });
        wait_until(|| scheduler.snapshot().waiting_encodes == 1).await;
        enc_cancel.cancel();
        assert!(matches!(enc_waiter.await.unwrap(), Err(ref e) if e == "Cancelled"));
        assert_eq!(scheduler.snapshot().waiting_encodes, 0);

        // Dropping a queued future via tokio::time::timeout must also decrement waiting_encodes.
        let timed = tokio::time::timeout(
            Duration::from_millis(25),
            scheduler.acquire_encoder(true, &active_cancel),
        )
        .await;
        assert!(timed.is_err());
        assert_eq!(scheduler.snapshot().waiting_encodes, 0);

        drop(g1);
        drop(c1);
        let snap = scheduler.snapshot();
        assert_eq!(snap.active_gpu, 0);
        assert_eq!(snap.active_cpu, 0);
    }

    #[tokio::test]
    async fn prefer_gpu_false_never_uses_gpu_and_zero_args_clamp_to_one() {
        let scheduler = Scheduler::new(0, 0, 0);
        let snap = scheduler.snapshot();
        assert_eq!((snap.max_downloads, snap.max_gpu, snap.max_cpu), (1, 1, 1));

        let cancel = CancellationToken::new();
        let cpu = scheduler.acquire_encoder(false, &cancel).await.unwrap();
        assert_eq!(cpu.kind(), EncoderSlotKind::Cpu);
        assert_eq!(scheduler.snapshot().active_gpu, 0);
        assert_eq!(scheduler.snapshot().active_cpu, 1);

        let pre_cancelled = CancellationToken::new();
        pre_cancelled.cancel();
        assert!(scheduler.acquire_download(&pre_cancelled).await.is_err());
        assert!(scheduler.acquire_encoder(true, &pre_cancelled).await.is_err());
        drop(cpu);
        assert_eq!(scheduler.snapshot().active_cpu, 0);
    }
}
