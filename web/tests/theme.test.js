import { afterEach, expect, test, vi } from 'vitest';
import { applyTheme, saveTheme, storedTheme } from '../src/theme.js';

afterEach(() => {
  localStorage.clear();
  document.documentElement.removeAttribute('data-theme');
  document.documentElement.removeAttribute('data-accent');
  document.querySelectorAll('meta[name="theme-color"]').forEach((node) => node.remove());
});

function addThemeMeta() {
  const meta = document.createElement('meta');
  meta.name = 'theme-color';
  document.head.append(meta);
  return meta;
}

test('reads valid stored values and falls back to light and green', () => {
  expect(storedTheme()).toEqual({ mode: 'light', accent: 'green' });
  localStorage.setItem('lichtwerk.mode', 'sepia');
  localStorage.setItem('lichtwerk.accent', 'purple');
  expect(storedTheme()).toEqual({ mode: 'light', accent: 'green' });
  localStorage.setItem('lichtwerk.mode', 'dark');
  localStorage.setItem('lichtwerk.accent', 'blue');
  expect(storedTheme()).toEqual({ mode: 'dark', accent: 'blue' });
});

test('applies partial theme updates to the document and meta theme-color', () => {
  const meta = addThemeMeta();
  expect(applyTheme({ mode: 'dark' })).toEqual({ mode: 'dark', accent: 'green' });
  expect(document.documentElement.dataset.theme).toBe('dark');
  expect(document.documentElement.dataset.accent).toBe('green');
  expect(meta.getAttribute('content')).toBe('#171717');

  localStorage.setItem('lichtwerk.mode', 'dark');
  expect(applyTheme({ accent: 'orange' })).toEqual({ mode: 'dark', accent: 'orange' });
  expect(document.documentElement.dataset.accent).toBe('orange');
  expect(meta.getAttribute('content')).toBe('#171717');
});

test('saves the chosen theme and keeps working without a meta tag', () => {
  expect(saveTheme({ mode: 'dark', accent: 'red' })).toEqual({ mode: 'dark', accent: 'red' });
  expect(localStorage.getItem('lichtwerk.mode')).toBe('dark');
  expect(localStorage.getItem('lichtwerk.accent')).toBe('red');
  expect(applyTheme({ mode: 'light' })).toEqual({ mode: 'light', accent: 'red' });
  expect(document.documentElement.dataset.theme).toBe('light');
});

test('keeps working when storage is unavailable', () => {
  vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
    throw new Error('storage unavailable');
  });
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('storage unavailable');
  });
  expect(storedTheme()).toEqual({ mode: 'light', accent: 'green' });
  expect(saveTheme({ accent: 'blue' })).toEqual({ mode: 'light', accent: 'blue' });
  expect(document.documentElement.dataset.accent).toBe('blue');
});
