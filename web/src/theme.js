export const MODES = [{ id: 'light' }, { id: 'dark' }];
export const ACCENTS = [
  { id: 'green', sample: '#204b3a' },
  { id: 'red', sample: '#7a2b24' },
  { id: 'blue', sample: '#1f4a7d' },
  { id: 'gray', sample: '#454e52' },
  { id: 'orange', sample: '#8f4a13' },
];

const MODE_KEY = 'lichtwerk.mode';
const ACCENT_KEY = 'lichtwerk.accent';
const THEME_COLORS = { light: '#f6f6f6', dark: '#171717' };

const allowed = (entries, value) => entries.some(entry => entry.id === value) ? value : null;

export function storedTheme() {
  let mode = null;
  let accent = null;
  try {
    mode = localStorage.getItem(MODE_KEY);
    accent = localStorage.getItem(ACCENT_KEY);
  } catch {
    // Storage can be unavailable in private browsing contexts.
  }
  return {
    mode: allowed(MODES, mode) ?? 'light',
    accent: allowed(ACCENTS, accent) ?? 'green',
  };
}

export function applyTheme({ mode, accent } = {}) {
  const current = storedTheme();
  const next = { mode: mode ?? current.mode, accent: accent ?? current.accent };
  const root = document.documentElement;
  root.dataset.theme = next.mode;
  root.dataset.accent = next.accent;
  document.querySelector('meta[name="theme-color"]')
    ?.setAttribute('content', THEME_COLORS[next.mode]);
  return next;
}

export function saveTheme({ mode, accent } = {}) {
  const next = applyTheme({ mode, accent });
  try {
    localStorage.setItem(MODE_KEY, next.mode);
    localStorage.setItem(ACCENT_KEY, next.accent);
  } catch {
    // Without storage the choice only lasts for the current visit.
  }
  return next;
}
