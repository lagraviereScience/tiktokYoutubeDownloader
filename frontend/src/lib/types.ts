export type Platform = 'youtube' | 'tiktok';
export type LinkKind = 'video' | 'playlist';
export type QualityPreset = 'original' | 'small' | 'normal' | 'high';
export type AudioFormat = 'm4a' | 'mp3' | 'opus' | 'wav' | 'flac';
export type EncoderKind = 'direct' | 'stream_copy' | 'nvenc' | 'cpu' | 'cpu_fallback';
export type EncoderMode =
  | 'browser_direct'
  | 'direct'
  | 'direct+remux'
  | 'mixed'
  | 'stream_copy'
  | 'stream_copy+cpu'
  | 'nvenc'
  | 'nvenc+cpu'
  | 'cpu'
  | 'cpu_fallback';
export type AudioStrategy =
  | 'copy'
  | 'transcode_aac'
  | 'transcode_mp3'
  | 'transcode_opus'
  | 'transcode_wav'
  | 'transcode_flac';

export type JobStage =
  | 'queued'
  | 'resolving_urls'
  | 'extracting_playlists'
  | 'extracting_direct_url'
  | 'direct_ready'
  | 'downloading'
  | 'remuxing'
  | 'compressing'
  | 'packaging_zip'
  | 'ready'
  | 'delivering'
  | 'completed'
  | 'partial_failure'
  | 'failed'
  | 'cancelled';

export type ItemStatus =
  | 'pending'
  | 'downloading'
  | 'remuxing'
  | 'compressing'
  | 'verifying'
  | 'ready'
  | 'failed'
  | 'cancelled';

export interface ValidatedLink {
  raw: string;
  canonical_url: string;
  platform: Platform;
  kind: LinkKind;
  id_hint: string | null;
  playlist_id: string | null;
}

export interface InvalidLink {
  raw: string;
  reason: string;
}

export interface ParsedInput {
  valid: ValidatedLink[];
  invalid: InvalidLink[];
  duplicate_count: number;
  youtube_video_count: number;
  youtube_playlist_count: number;
  tiktok_count: number;
}

export interface SizeBudget {
  feasible: boolean;
  hard_limit_bytes: number;
  container_overhead_bytes: number;
  available_media_bytes: number;
  audio_bps: number;
  video_bps: number;
  max_height_hint: number;
  audio_reduced: boolean;
  warning: string | null;
  infeasibility_reason: string | null;
}

export interface JobItemRecord {
  id: string;
  job_id: string;
  position: number;
  platform: Platform;
  title: string;
  duration_seconds: number | null;
  status: ItemStatus;
  download_progress: number | null;
  compress_progress: number | null;
  encoder_used: EncoderKind | null;
  audio_strategy: AudioStrategy | null;
  audio_bitrate_kbps: number | null;
  output_filename: string | null;
  output_size_bytes: number | null;
  warning: string | null;
  error: string | null;
}

export interface JobRecord {
  id: string;
  stage: JobStage;
  quality: QualityPreset;
  max_size_mb: number | null;
  audio_only: boolean;
  audio_format: AudioFormat;
  total_items: number;
  completed_items: number;
  failed_items: number;
  active_items: number;
  current_title: string | null;
  overall_progress: number | null;
  encoder_mode: EncoderMode | null;
  output_filename: string | null;
  output_kind: 'mp4' | 'audio' | 'zip' | 'direct' | null;
  output_size_bytes: number | null;
  warnings: string[];
  error: string | null;
  created_at: string;
  updated_at: string;
  expires_at: string;
  items: JobItemRecord[];
}

export interface HealthInfo {
  status: 'ok' | 'degraded';
  version: string;
  encoder: {
    nvenc_available: boolean;
    nvenc_reason: string | null;
    libx264_available: boolean;
    ffmpeg_version: string;
  };
  downloader: {
    ytdlp_available: boolean;
    ytdlp_version: string;
  };
  invidious: {
    enabled: boolean;
    reachable: boolean;
    source: string | null;
    detail: string;
  };
  limits: {
    max_links_per_request: number;
    max_playlist_items: number;
    retention_minutes: number;
  };
}
