import type { AudioFormat, HealthInfo, JobRecord, QualityPreset } from './types';

export interface CreateJobResult {
  job: JobRecord;
  download_token: string;
}

const STORAGE_KEY = 'tydl_active_job';

export interface StoredJobRef {
  id: string;
  token: string;
}

export function saveActiveJob(ref: StoredJobRef): void {
  try {
    sessionStorage.setItem(STORAGE_KEY, JSON.stringify(ref));
  } catch {
    // Ignore storage errors (private mode, etc.).
  }
}

export function loadActiveJob(): StoredJobRef | null {
  try {
    const raw = sessionStorage.getItem(STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<StoredJobRef>;
    if (typeof parsed.id === 'string' && typeof parsed.token === 'string') {
      return { id: parsed.id, token: parsed.token };
    }
  } catch {
    // Ignore malformed storage.
  }
  return null;
}

export function clearActiveJob(): void {
  try {
    sessionStorage.removeItem(STORAGE_KEY);
  } catch {
    // Ignore.
  }
}

export async function fetchHealth(): Promise<HealthInfo> {
  const res = await fetch('/api/health', { cache: 'no-store' });
  if (!res.ok) {
    throw new Error('Server health check reported degraded status.');
  }
  return (await res.json()) as HealthInfo;
}

export async function createJob(
  input: string,
  quality: QualityPreset,
  maxSizeMb: number | null,
  downloadEntirePlaylist = true,
  audioOnly = false,
  audioFormat: AudioFormat = 'm4a',
  preferDirect = false
): Promise<CreateJobResult> {
  const res = await fetch('/api/jobs', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({
      input,
      quality,
      max_size_mb: audioOnly ? null : maxSizeMb,
      audio_only: audioOnly,
      audio_format: audioFormat,
      download_entire_playlist: downloadEntirePlaylist,
      prefer_direct: preferDirect
    })
  });

  const payload = await res.json().catch(() => ({}));
  if (!res.ok) {
    const msg = typeof payload?.error === 'string' ? payload.error : 'Unable to start download job.';
    throw new Error(msg);
  }
  return payload as CreateJobResult;
}

export async function fetchJob(jobId: string, token: string): Promise<JobRecord> {
  const res = await fetch(`/api/jobs/${encodeURIComponent(jobId)}`, {
    cache: 'no-store',
    headers: { Authorization: `Bearer ${token}` }
  });
  if (!res.ok) {
    const payload = await res.json().catch(() => ({}));
    throw new Error(typeof payload?.error === 'string' ? payload.error : 'Job unavailable or expired.');
  }
  return (await res.json()) as JobRecord;
}

export async function cancelJob(jobId: string, token: string): Promise<void> {
  const res = await fetch(`/api/jobs/${encodeURIComponent(jobId)}/cancel`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${token}` }
  });
  if (!res.ok) {
    const payload = await res.json().catch(() => ({}));
    throw new Error(
      typeof payload?.error === 'string'
        ? payload.error
        : 'Could not cancel this job.'
    );
  }
}

export async function sendHeartbeat(
  jobId: string,
  token: string
): Promise<{ active_download: boolean; expires_at: string } | null> {
  const res = await fetch(`/api/jobs/${encodeURIComponent(jobId)}/heartbeat`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${token}` }
  });
  if (!res.ok) return null;
  return (await res.json()) as { active_download: boolean; expires_at: string };
}

export function buildDownloadUrl(jobId: string, token: string): string {
  return `/api/jobs/${encodeURIComponent(jobId)}/download?token=${encodeURIComponent(token)}`;
}

export function buildDirectDownloadUrl(jobId: string, token: string): string {
  return `/api/jobs/${encodeURIComponent(jobId)}/direct?token=${encodeURIComponent(token)}`;
}

export async function requestServerFallback(jobId: string, token: string): Promise<void> {
  const res = await fetch(`/api/jobs/${encodeURIComponent(jobId)}/fallback`, {
    method: 'POST',
    headers: { Authorization: `Bearer ${token}` }
  });
  if (!res.ok) {
    const payload = await res.json().catch(() => ({}));
    throw new Error(
      typeof payload?.error === 'string'
        ? payload.error
        : 'Could not switch to server download.'
    );
  }
}

/**
 * Subscribe to live job snapshots via Server-Sent Events with bounded reconnect backoff.
 */
export function subscribeJobEvents(
  jobId: string,
  token: string,
  onUpdate: (job: JobRecord) => void,
  onConnectionChange: (connected: boolean) => void
): () => void {
  let closed = false;
  let retries = 0;
  let source: EventSource | null = null;
  let timer: number | undefined;

  const connect = () => {
    if (closed) return;
    const url = `/api/jobs/${encodeURIComponent(jobId)}/events?token=${encodeURIComponent(token)}`;
    source = new EventSource(url);

    source.onopen = () => {
      retries = 0;
      onConnectionChange(true);
    };

    source.addEventListener('job', (ev: MessageEvent) => {
      try {
        const record = JSON.parse(ev.data) as JobRecord;
        onUpdate(record);
        if (
          record.stage === 'completed' ||
          record.stage === 'failed' ||
          record.stage === 'cancelled'
        ) {
          closed = true;
          source?.close();
          onConnectionChange(true);
        }
      } catch {
        // Ignore malformed event chunk.
      }
    });

    source.onerror = async () => {
      source?.close();
      onConnectionChange(false);
      if (closed) return;
      // Stop reconnecting permanently only if job expired or token rejected (403/404).
      try {
        const probe = await fetch(`/api/jobs/${encodeURIComponent(jobId)}`, {
          cache: 'no-store',
          headers: { Authorization: `Bearer ${token}` }
        });
        if (probe.status === 403 || probe.status === 404) {
          closed = true;
          return;
        }
      } catch {
        // Transient network error — keep retrying with backoff.
      }
      retries += 1;
      const delayMs = Math.min(1000 * 2 ** Math.min(retries, 4), 12000);
      timer = window.setTimeout(connect, delayMs);
    };
  };

  connect();

  return () => {
    closed = true;
    if (timer !== undefined) window.clearTimeout(timer);
    source?.close();
  };
}
