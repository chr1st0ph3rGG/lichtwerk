import { render, screen, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import SettingsModal from '../src/SettingsModal.svelte';

const root = () => document.documentElement;
const previews = {
  grid: { format: 'webp', quality: 80 },
  large: { format: 'webp', quality: 88 },
  defaults: {
    grid: { format: 'webp', quality: 80 },
    large: { format: 'webp', quality: 88 }
  },
  overrides: {
    grid: { format: false, quality: false },
    large: { format: false, quality: false }
  },
  persistent_bytes: 42000,
  large_bytes: 1800000
};

beforeEach(() => {
  localStorage.clear();
  root().removeAttribute('data-theme');
  root().removeAttribute('data-accent');
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json(previews))
  );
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

test('closing the dialog reports back to the page', async () => {
  const onclose = vi.fn();
  const user = userEvent.setup();
  render(SettingsModal, { onclose });

  await user.click(screen.getByRole('button', { name: 'Close' }));

  expect(onclose).toHaveBeenCalledOnce();
});

test('saves independent formats and qualities for the two preview sizes', async () => {
  const user = userEvent.setup();
  render(SettingsModal, { onclose: () => {} });
  const grid = within(await screen.findByRole('group', { name: 'Grid thumbnails' }));
  const large = within(screen.getByRole('group', { name: 'Large photo previews' }));
  expect(grid.getByText('42 kB used')).toBeTruthy();
  expect(large.getByText('1.8 MB used')).toBeTruthy();
  expect(large.queryByRole('option', { name: 'JPEG' })).toBeNull();
  await user.selectOptions(grid.getByLabelText('Format'), 'jpeg');
  await user.selectOptions(large.getByLabelText('Format'), 'avif');
  await user.clear(large.getByLabelText('Quality (1–100)'));
  await user.type(large.getByLabelText('Quality (1–100)'), '75');
  await user.click(screen.getByRole('button', { name: 'Save preview settings' }));
  expect(fetch).toHaveBeenLastCalledWith(
    '/api/preview-settings',
    expect.objectContaining({
      method: 'POST',
      body: JSON.stringify({
        grid: { format: 'jpeg', quality: 80 },
        large: { format: 'avif', quality: 75 }
      })
    })
  );
  expect(await screen.findByText('Preview settings saved')).toBeTruthy();
});

test('confirms and clears each cache independently without resetting unsaved settings', async () => {
  const user = userEvent.setup();
  fetch.mockImplementation(async (path, options) => {
    if (path === '/api/preview-settings/clear-cache') {
      return Response.json(
        JSON.parse(options.body) === 'large'
          ? { persistent_bytes: 42000, large_bytes: 0 }
          : { persistent_bytes: 0, large_bytes: 0 }
      );
    }
    return Response.json(previews);
  });
  render(SettingsModal, { onclose: () => {} });
  const grid = within(await screen.findByRole('group', { name: 'Grid thumbnails' }));
  const large = within(screen.getByRole('group', { name: 'Large photo previews' }));
  await user.selectOptions(grid.getByLabelText('Format'), 'avif');
  await user.click(large.getByRole('button', { name: 'Clear previews' }));
  await user.click(large.getByRole('button', { name: 'Cancel' }));
  expect(fetch).toHaveBeenCalledTimes(1);
  await user.click(large.getByRole('button', { name: 'Clear previews' }));
  await user.click(large.getByRole('button', { name: 'Clear cache' }));
  expect(fetch).toHaveBeenLastCalledWith(
    '/api/preview-settings/clear-cache',
    expect.objectContaining({ method: 'POST', body: '"large"' })
  );
  expect(await screen.findByText('Large preview removal queued')).toBeTruthy();
  expect(grid.getByText('42 kB used')).toBeTruthy();
  expect(large.getByText('0 B used')).toBeTruthy();
  expect(grid.getByLabelText('Format').value).toBe('avif');

  await user.click(grid.getByRole('button', { name: 'Clear thumbnails' }));
  await user.click(grid.getByRole('button', { name: 'Clear cache' }));
  expect(fetch).toHaveBeenLastCalledWith(
    '/api/preview-settings/clear-cache',
    expect.objectContaining({ method: 'POST', body: '"grid"' })
  );
  expect(await screen.findByText('Thumbnail removal queued')).toBeTruthy();
  expect(grid.getByText('0 B used')).toBeTruthy();
});

test('disables preview options controlled by environment variables and names the variable', async () => {
  fetch.mockImplementation(async () =>
    Response.json({
      ...previews,
      grid: { format: 'jpeg', quality: 85 },
      large: { format: 'avif', quality: 75 },
      overrides: {
        grid: { format: true, quality: true },
        large: { format: false, quality: true }
      }
    })
  );
  render(SettingsModal, { onclose: () => {} });
  const grid = within(await screen.findByRole('group', { name: 'Grid thumbnails' }));
  const large = within(screen.getByRole('group', { name: 'Large photo previews' }));

  expect(
    grid.getByText('Set by GALLERY_PREVIEW_GRID_FORMAT, GALLERY_PREVIEW_GRID_QUALITY; changes here are disabled.')
  ).toBeTruthy();
  expect(grid.getByLabelText('Format').disabled).toBe(true);
  expect(grid.getByLabelText('Quality (1–100)').disabled).toBe(true);
  expect(large.getByText('Set by GALLERY_PREVIEW_LARGE_QUALITY; changes here are disabled.')).toBeTruthy();
  expect(large.getByLabelText('Format').disabled).toBe(false);
  expect(large.getByLabelText('Quality (1–100)').disabled).toBe(true);
  expect(screen.getByRole('button', { name: 'Reset to defaults' }).disabled).toBe(false);
});

test('disables the reset button when environment variables control every preview option', async () => {
  fetch.mockImplementation(async () =>
    Response.json({
      ...previews,
      overrides: {
        grid: { format: true, quality: true },
        large: { format: true, quality: true }
      }
    })
  );
  render(SettingsModal, { onclose: () => {} });

  const reset = await screen.findByRole('button', { name: 'Reset to defaults' });
  expect(reset.disabled).toBe(true);
});

test('resets preview formats and qualities to the default values', async () => {
  const changed = {
    ...previews,
    grid: { format: 'jpeg', quality: 55 },
    large: { format: 'avif', quality: 65 }
  };
  fetch.mockImplementation(async (path, options) => {
    if (options?.method === 'POST' && path === '/api/preview-settings') {
      return Response.json(previews);
    }
    return Response.json(changed);
  });
  const user = userEvent.setup();
  render(SettingsModal, { onclose: () => {} });
  const grid = within(await screen.findByRole('group', { name: 'Grid thumbnails' }));
  const large = within(screen.getByRole('group', { name: 'Large photo previews' }));

  await user.click(screen.getByRole('button', { name: 'Reset to defaults' }));

  expect(fetch).toHaveBeenLastCalledWith(
    '/api/preview-settings',
    expect.objectContaining({
      method: 'POST',
      body: JSON.stringify({ grid: previews.defaults.grid, large: previews.defaults.large })
    })
  );
  expect(await screen.findByText('Preview settings reset to defaults')).toBeTruthy();
  expect(grid.getByLabelText('Format').value).toBe('webp');
  expect(grid.getByLabelText('Quality (1–100)').value).toBe('80');
  expect(large.getByLabelText('Format').value).toBe('webp');
  expect(large.getByLabelText('Quality (1–100)').value).toBe('88');
});
