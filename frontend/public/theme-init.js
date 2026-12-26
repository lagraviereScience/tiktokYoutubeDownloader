(function () {
  var hasOwn = Object.prototype.hasOwnProperty;
  var VALID_MODES = { light: true, dark: true };
  var VALID_THEMES = {
    default: true,
    pink: true,
    yellow: true,
    green: true,
    'flash-green': true,
    blue: true,
    violet: true
  };
  var BG_COLORS = {
    light: {
      default: '#f3f4f1',
      pink: '#f9f2f5',
      yellow: '#f8f5ec',
      green: '#f1f5f2',
      'flash-green': '#f0f9f2',
      blue: '#eef5fb',
      violet: '#f4f2f9'
    },
    dark: {
      default: '#101419',
      pink: '#161014',
      yellow: '#15130d',
      green: '#101612',
      'flash-green': '#0b130c',
      blue: '#0c141f',
      violet: '#13111c'
    }
  };

  var MODE_KEY = 'tydl_appearance_mode';
  var THEME_KEY = 'tydl_color_theme';

  var mode = null;
  var theme = 'default';

  try {
    var storedMode = localStorage.getItem(MODE_KEY);
    if (storedMode && hasOwn.call(VALID_MODES, storedMode)) {
      mode = storedMode;
    }
    var storedTheme = localStorage.getItem(THEME_KEY);
    if (storedTheme && hasOwn.call(VALID_THEMES, storedTheme)) {
      theme = storedTheme;
    }
  } catch (_) {
    // Storage may be unavailable in restricted contexts.
  }

  if (!mode) {
    try {
      mode = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
    } catch (_) {
      mode = 'light';
    }
  }

  var root = document.documentElement;
  root.setAttribute('data-mode', mode);
  root.setAttribute('data-theme', theme);
  root.style.colorScheme = mode;

  var meta = document.querySelector('meta[name="theme-color"]');
  if (meta && BG_COLORS[mode] && hasOwn.call(BG_COLORS[mode], theme)) {
    meta.setAttribute('content', BG_COLORS[mode][theme]);
  }
})();
