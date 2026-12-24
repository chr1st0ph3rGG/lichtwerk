import { render, screen } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import SettingsModal from '../src/SettingsModal.svelte';

const root = () => document.documentElement;

beforeEach(() => {
  localStorage.clear();
  root().removeAttribute('data-theme');
  root().removeAttribute('data-accent');
});

afterEach(() => vi.unstubAllGlobals());

test('opens with the default light theme and green accent selected', () => {
  render(SettingsModal, { onclose: () => {} });

  expect(screen.getByRole('dialog', { name: 'Settings' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Light' }).getAttribute('aria-pressed')).toBe('true');
  expect(screen.getByRole('button', { name: 'Dark' }).getAttribute('aria-pressed')).toBe('false');
  expect(screen.getByRole('button', { name: 'Green' }).getAttribute('aria-pressed')).toBe('true');
  expect(screen.getByRole('button', { name: 'Blue' }).getAttribute('aria-pressed')).toBe('false');
});

test('switching the mode and accent applies them to the page and stores them', async () => {
  const user = userEvent.setup();
  render(SettingsModal, { onclose: () => {} });

  await user.click(screen.getByRole('button', { name: 'Dark' }));
  expect(root().dataset.theme).toBe('dark');
  await user.click(screen.getByRole('button', { name: 'Blue' }));
  expect(root().dataset.accent).toBe('blue');

  expect(localStorage.getItem('lichtwerk.mode')).toBe('dark');
  expect(localStorage.getItem('lichtwerk.accent')).toBe('blue');
  expect(screen.getByRole('button', { name: 'Dark' }).getAttribute('aria-pressed')).toBe('true');
  expect(screen.getByRole('button', { name: 'Blue' }).getAttribute('aria-pressed')).toBe('true');
});

test('reopens with a previously saved choice selected', () => {
  localStorage.setItem('lichtwerk.mode', 'dark');
  localStorage.setItem('lichtwerk.accent', 'orange');

  render(SettingsModal, { onclose: () => {} });

  expect(screen.getByRole('button', { name: 'Dark' }).getAttribute('aria-pressed')).toBe('true');
  expect(screen.getByRole('button', { name: 'Orange' }).getAttribute('aria-pressed')).toBe('true');
});

test('ignores stored values the settings do not offer', () => {
  localStorage.setItem('lichtwerk.mode', 'sepia');
  localStorage.setItem('lichtwerk.accent', 'purple');

  render(SettingsModal, { onclose: () => {} });

  expect(screen.getByRole('button', { name: 'Light' }).getAttribute('aria-pressed')).toBe('true');
  expect(screen.getByRole('button', { name: 'Green' }).getAttribute('aria-pressed')).toBe('true');
});

test('keeps appearance and performance diagnostics in settings without preview settings', () => {
  const fetch = vi.fn();
  vi.stubGlobal('fetch', fetch);
  render(SettingsModal, { onclose: () => {} });

  expect(screen.getByRole('heading', { name: 'Color mode' })).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Performance diagnostics' })).toBeTruthy();
  expect(screen.queryByRole('heading', { name: 'Preview encoding' })).toBeNull();
  expect(screen.queryByRole('button', { name: 'Save preview settings' })).toBeNull();
  expect(fetch).not.toHaveBeenCalled();
});

test('closing the dialog reports back to the page', async () => {
  const onclose = vi.fn();
  const user = userEvent.setup();
  render(SettingsModal, { onclose });

  await user.click(screen.getByRole('button', { name: 'Close' }));

  expect(onclose).toHaveBeenCalledOnce();
});
