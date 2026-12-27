import type { ParsedInput, QualityPreset, SizeBudget } from './types';

interface WasmExports {
  parse_links_json: (input: string) => string;
  validate_max_size_json: (mb: number) => string;
  estimate_size_budget_json: (maxMb: number, durationSeconds: number, quality: string) => string;
  format_bytes_label: (bytes: number) => string;
  preview_filename: (title: string, fallbackId: string) => string;
}

let wasmMod: WasmExports | null = null;
let loadPromise: Promise<boolean> | null = null;

/** Dynamically initialize the Rust/WASM validation module built from `crates/tydl-wasm`. */
export async function initWasm(): Promise<boolean> {
  if (wasmMod) return true;
  if (loadPromise) return loadPromise;

  loadPromise = (async () => {
    try {
      const mod = await import('../wasm/tydl_wasm.js');
      if (typeof mod.default === 'function') {
        await mod.default();
      }
      wasmMod = {
        parse_links_json: mod.parse_links_json,
        validate_max_size_json: mod.validate_max_size_json,
        estimate_size_budget_json: mod.estimate_size_budget_json,
        format_bytes_label: mod.format_bytes_label,
        preview_filename: mod.preview_filename
      };
      return true;
    } catch {
      wasmMod = null;
      return false;
    }
  })();

  return loadPromise;
}

export function isWasmReady(): boolean {
  return wasmMod !== null;
}

export function parseLinks(input: string): ParsedInput {
  if (wasmMod) {
    try {
      return JSON.parse(wasmMod.parse_links_json(input)) as ParsedInput;
    } catch {
      // Fall through to minimal JS parser only if WASM failed unexpectedly.
    }
  }
  return emptyParsedInput();
}

export function parseMaxSizeInput(raw: string | number | null | undefined): number | null {
  if (raw === null || raw === undefined) return null;
  if (typeof raw === 'number') {
    return Number.isFinite(raw) ? raw : NaN;
  }
  const trimmed = raw.trim();
  if (!trimmed) return null;
  return Number(trimmed);
}

export function validateMaxSize(mb: number): { ok: boolean; error: string | null } {
  if (wasmMod) {
    try {
      return JSON.parse(wasmMod.validate_max_size_json(mb)) as { ok: boolean; error: string | null };
    } catch {
      // Fall through.
    }
  }
  if (!Number.isFinite(mb) || mb < 0.5) {
    return { ok: false, error: 'Maximum size must be at least 0.5 MB' };
  }
  if (mb > 10000) {
    return { ok: false, error: 'Maximum size cannot exceed 10000 MB' };
  }
  return { ok: true, error: null };
}

export function estimateBudget(
  maxMb: number,
  durationSeconds: number,
  quality: QualityPreset
): SizeBudget | null {
  if (!wasmMod) return null;
  try {
    return JSON.parse(wasmMod.estimate_size_budget_json(maxMb, durationSeconds, quality)) as SizeBudget;
  } catch {
    return null;
  }
}

export function formatBytes(bytes: number | null | undefined): string {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return '—';
  if (wasmMod) {
    try {
      return wasmMod.format_bytes_label(bytes);
    } catch {
      // Fall through.
    }
  }
  if (bytes >= 1_000_000_000) return `${(bytes / 1_000_000_000).toFixed(2)} GB`;
  if (bytes >= 1_000_000) return `${(bytes / 1_000_000).toFixed(2)} MB`;
  if (bytes >= 1_000) return `${(bytes / 1_000).toFixed(1)} KB`;
  return `${Math.floor(bytes)} B`;
}

export function emptyParsedInput(): ParsedInput {
  return {
    valid: [],
    invalid: [],
    duplicate_count: 0,
    youtube_video_count: 0,
    youtube_playlist_count: 0,
    tiktok_count: 0
  };
}
