export type AppearanceMode = 'light' | 'dark';

export type ColorThemeId =
  | 'default'
  | 'pink'
  | 'yellow'
  | 'green'
  | 'flash-green'
  | 'blue'
  | 'violet';

export interface ColorThemeOption {
  id: ColorThemeId;
  label: string;
  lightSwatch: string;
  lightContrast: string;
  darkSwatch: string;
  darkContrast: string;
  /** Preview edge color for clear swatch visibility against matching surfaces. */
  ringHint: string;
}

export const MODE_STORAGE_KEY = 'tydl_appearance_mode';
export const THEME_STORAGE_KEY = 'tydl_color_theme';

export const COLOR_THEMES: ColorThemeOption[] = [
  { id: 'default', label: 'Default', lightSwatch: '#1d4ed8', lightContrast: '#ffffff', darkSwatch: '#60a5fa', darkContrast: '#081629', ringHint: '#1d4ed8' },
  { id: 'pink', label: 'Pink', lightSwatch: '#be185d', lightContrast: '#ffffff', darkSwatch: '#f472b6', darkContrast: '#1f0813', ringHint: '#be185d' },
  { id: 'yellow', label: 'Yellow', lightSwatch: '#eab308', lightContrast: '#1a1300', darkSwatch: '#facc15', darkContrast: '#181202', ringHint: '#a16207' },
  { id: 'green', label: 'Green', lightSwatch: '#166534', lightContrast: '#ffffff', darkSwatch: '#4caf7d', darkContrast: '#061b10', ringHint: '#166534' },
  { id: 'flash-green', label: 'Flash Green', lightSwatch: '#22ff66', lightContrast: '#05200e', darkSwatch: '#39ff14', darkContrast: '#041803', ringHint: '#0b6b28' },
  { id: 'blue', label: 'Blue', lightSwatch: '#0369a1', lightContrast: '#ffffff', darkSwatch: '#38bdf8', darkContrast: '#061826', ringHint: '#0369a1' },
  { id: 'violet', label: 'Violet', lightSwatch: '#6d28d9', lightContrast: '#ffffff', darkSwatch: '#a78bfa', darkContrast: '#140d26', ringHint: '#6d28d9' }
];

const VALID_MODE_SET = new Set<string>(['light', 'dark']);
const VALID_THEME_SET = new Set<string>(COLOR_THEMES.map((t) => t.id));

export function isAppearanceMode(value: unknown): value is AppearanceMode {
  return typeof value === 'string' && VALID_MODE_SET.has(value);
}

export function isColorThemeId(value: unknown): value is ColorThemeId {
  return typeof value === 'string' && VALID_THEME_SET.has(value);
}

export function getSystemAppearanceMode(): AppearanceMode {
  try {
    return window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
  } catch {
    return 'light';
  }
}

export function loadStoredAppearanceMode(): AppearanceMode | null {
  try {
    const raw = localStorage.getItem(MODE_STORAGE_KEY);
    return isAppearanceMode(raw) ? raw : null;
  } catch {
    return null;
  }
}

export function loadStoredColorTheme(): ColorThemeId {
  try {
    const raw = localStorage.getItem(THEME_STORAGE_KEY);
    return isColorThemeId(raw) ? raw : 'default';
  } catch {
    return 'default';
  }
}

export function saveAppearanceMode(mode: AppearanceMode): void {
  try {
    localStorage.setItem(MODE_STORAGE_KEY, mode);
  } catch {
    // Ignore storage errors (private mode, quota, etc.).
  }
}

export function saveColorTheme(theme: ColorThemeId): void {
  try {
    localStorage.setItem(THEME_STORAGE_KEY, theme);
  } catch {
    // Ignore storage errors.
  }
}

export function applyTheme(mode: AppearanceMode, theme: ColorThemeId): void {
  const root = document.documentElement;
  root.setAttribute('data-mode', mode);
  root.setAttribute('data-theme', theme);
  root.style.colorScheme = mode;

  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) {
    const bg = getComputedStyle(root).getPropertyValue('--color-background').trim();
    if (bg) meta.setAttribute('content', bg);
  }
}

export function subscribeSystemAppearance(onChange: (mode: AppearanceMode) => void): () => void {
  try {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    const handler = (ev: MediaQueryListEvent) => onChange(ev.matches ? 'dark' : 'light');
    mq.addEventListener('change', handler);
    return () => mq.removeEventListener('change', handler);
  } catch {
    return () => {};
  }
}

export function findThemeOption(id: ColorThemeId): ColorThemeOption {
  return COLOR_THEMES.find((t) => t.id === id) ?? COLOR_THEMES[0];
}

export function preferredScrollBehavior(): ScrollBehavior {
  try {
    return window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth';
  } catch {
    return 'auto';
  }
}
