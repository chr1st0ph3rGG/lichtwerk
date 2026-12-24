import { render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import ImportPage from '../src/ImportPage.svelte';
import PreviewSettings from '../src/PreviewSettings.svelte';

const gridBytes = Math.round(12.483 * 1024 ** 3);
const largeBytes = Math.round(8.214 * 1024 ** 3);

const previews = (overrides = {}) => ({
  grid: { format: 'webp', quality: 85 },
  large: { format: 'webp', quality: 92 },
  defaults: {
    grid: { format: 'webp', quality: 85 },
    large: { format: 'webp', quality: 92 }
  },
  overrides: {
    grid: { format: false, quality: false },
    large: { format: false, quality: false }
  },
  persistent_bytes: gridBytes,
  large_bytes: largeBytes,
  progress: {
    grid: { generated: 18423, missing: 6077, total: 24500, queued: 0, failed: 0, percent: 75.2 },
    large: { generated: 8214, missing: 1786, total: 10000, queued: 0, failed: 0, percent: 82.1 }
  },
  ...overrides
});

function stubFetch(handler) {
  const fetch = vi.fn(handler);
  vi.stubGlobal('fetch', fetch);
  return fetch;
}

beforeEach(() => {
  vi.useRealTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
});

test('shows encoding defaults, progress bars, missing counts and precise binary cache sizes', async () => {
  stubFetch(async () => Response.json(previews()));
  render(PreviewSettings);

  const grid = within(await screen.findByRole('group', { name: 'Grid thumbnails' }));
  const large = within(screen.getByRole('group', { name: 'Large photo previews' }));

  expect(grid.getByLabelText('Format').value).toBe('webp');
  expect(grid.getByLabelText('Quality (1–100)').value).toBe('85');
  expect(large.getByLabelText('Format').value).toBe('webp');
  expect(large.getByLabelText('Quality (1–100)').value).toBe('92');

  const gridBar = grid.getByRole('progressbar', { name: 'Grid thumbnails' });
  expect(gridBar.getAttribute('aria-valuenow')).toBe('75.2');
  expect(grid.getByText('18,423 / 24,500 generated (75.2%)')).toBeTruthy();
  expect(grid.getByText('6,077 missing')).toBeTruthy();
  expect(grid.getByText('12.483 GiB (12,782.59 MiB) used')).toBeTruthy();
  expect(large.getByRole('progressbar', { name: 'Large photo previews' }).getAttribute('aria-valuenow')).toBe('82.1');
  expect(large.getByText('8.214 GiB (8,411.14 MiB) used')).toBeTruthy();
  expect(grid.queryByText(/queued/)).toBeNull();
  expect(large.queryByText(/queued/)).toBeNull();
});

test('shows queued and failed previews only when present and handles zero totals', async () => {
  stubFetch(async () =>
    Response.json(
      previews({
        progress: {
          grid: { generated: 3, missing: 7, total: 10, queued: 4, failed: 2, percent: 30 },
          large: { generated: 0, missing: 0, total: 0, queued: 0, failed: 0, percent: 0 }
        }
      })
    )
  );
  render(PreviewSettings);
  const grid = within(await screen.findByRole('group', { name: 'Grid thumbnails' }));
  const large = within(screen.getByRole('group', { name: 'Large photo previews' }));

  expect(grid.getByText('3 / 10 generated (30.0%)')).toBeTruthy();
  expect(grid.getByText('7 missing')).toBeTruthy();
  expect(grid.getByText('· 4 queued')).toBeTruthy();
  expect(grid.getByText('· 2 failed')).toBeTruthy();
  expect(large.getByRole('progressbar', { name: 'Large photo previews' }).getAttribute('aria-valuenow')).toBe('0');
  expect(large.getByText('0 / 0 generated (0.0%)')).toBeTruthy();
});

test('loads the preview section on the import page', async () => {
  stubFetch(async () => Response.json(previews()));
  render(ImportPage, {
    scan: { state: 'done', source_online: true, files: 3, directories: 1, skipped: [] },
    monitor: { failures: [], retry: vi.fn() }
  });

  expect(await screen.findByRole('heading', { name: 'Preview encoding' })).toBeTruthy();
  expect(await screen.findByRole('group', { name: 'Grid thumbnails' })).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Preview failures' })).toBeTruthy();
});

test('saves independent formats and qualities for the two preview sizes', async () => {
  const fetch = stubFetch(async (path, options) => {
    if (options?.method === 'POST' && path === '/api/preview-settings') {
      const body = JSON.parse(options.body);
      return Response.json(previews(body));
    }
    return Response.json(previews());
  });
  const user = userEvent.setup();
  render(PreviewSettings);
  const grid = within(await screen.findByRole('group', { name: 'Grid thumbnails' }));
  const large = within(screen.getByRole('group', { name: 'Large photo previews' }));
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
        grid: { format: 'jpeg', quality: 85 },
        large: { format: 'avif', quality: 75 }
      })
    })
  );
  expect(await screen.findByText('Preview settings saved')).toBeTruthy();
});

test('confirms and clears each cache independently without resetting unsaved settings', async () => {
  const fetch = stubFetch(async (path, options) => {
    if (path === '/api/preview-settings/clear-cache') {
      const group = JSON.parse(options.body);
      return Response.json(
        group === 'large'
          ? previews({
              large_bytes: 0,
              progress: {
                ...previews().progress,
                large: { generated: 0, missing: 10000, total: 10000, queued: 0, failed: 0, percent: 0 }
              }
            })
          : previews({
              persistent_bytes: 0,
              progress: {
                ...previews().progress,
                grid: { generated: 0, missing: 24500, total: 24500, queued: 0, failed: 0, percent: 0 }
              }
            })
      );
    }
    return Response.json(previews());
  });
  const user = userEvent.setup();
  render(PreviewSettings);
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
  expect(grid.getByText('12.483 GiB (12,782.59 MiB) used')).toBeTruthy();
  expect(large.getByText('0 B used')).toBeTruthy();
  expect(large.getByText('0 / 10,000 generated (0.0%)')).toBeTruthy();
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
  stubFetch(async () =>
    Response.json(
      previews({
        grid: { format: 'jpeg', quality: 85 },
        large: { format: 'avif', quality: 75 },
        overrides: {
          grid: { format: true, quality: true },
          large: { format: false, quality: true }
        }
      })
    )
  );
  render(PreviewSettings);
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
  stubFetch(async () =>
    Response.json(
      previews({
        overrides: {
          grid: { format: true, quality: true },
          large: { format: true, quality: true }
        }
      })
    )
  );
  render(PreviewSettings);

  const reset = await screen.findByRole('button', { name: 'Reset to defaults' });
  expect(reset.disabled).toBe(true);
});

test('resets preview formats and qualities to the default values', async () => {
  const changed = previews({
    grid: { format: 'jpeg', quality: 55 },
    large: { format: 'avif', quality: 65 }
  });
  const fetch = stubFetch(async (path, options) => {
    if (options?.method === 'POST' && path === '/api/preview-settings') return Response.json(previews());
    return Response.json(changed);
  });
  const user = userEvent.setup();
  render(PreviewSettings);
  const grid = within(await screen.findByRole('group', { name: 'Grid thumbnails' }));
  const large = within(screen.getByRole('group', { name: 'Large photo previews' }));

  await user.click(screen.getByRole('button', { name: 'Reset to defaults' }));

  expect(fetch).toHaveBeenLastCalledWith(
    '/api/preview-settings',
    expect.objectContaining({
      method: 'POST',
      body: JSON.stringify({ grid: previews().defaults.grid, large: previews().defaults.large })
    })
  );
  expect(await screen.findByText('Preview settings reset to defaults')).toBeTruthy();
  expect(grid.getByLabelText('Format').value).toBe('webp');
  expect(grid.getByLabelText('Quality (1–100)').value).toBe('85');
  expect(large.getByLabelText('Format').value).toBe('webp');
  expect(large.getByLabelText('Quality (1–100)').value).toBe('92');
});

test('polls progress while mounted without overwriting unsaved changes and stops on unmount', async () => {
  vi.useFakeTimers();
  let polled = 0;
  const fetch = stubFetch(async (path) => {
    if (path === '/api/preview-progress') {
      polled += 1;
      return Response.json(
        previews({
          persistent_bytes: gridBytes,
          progress: {
            grid: { generated: 19000, missing: 5500, total: 24500, queued: 12, failed: 1, percent: 77.6 },
            large: { generated: 9000, missing: 1000, total: 10000, queued: 0, failed: 0, percent: 90 }
          }
        })
      );
    }
    return Response.json(previews());
  });
  const view = render(PreviewSettings);
  await vi.advanceTimersByTimeAsync(0);
  const grid = within(screen.getByRole('group', { name: 'Grid thumbnails' }));
  await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).selectOptions(grid.getByLabelText('Format'), 'avif');
  expect(grid.getByText('18,423 / 24,500 generated (75.2%)')).toBeTruthy();

  await vi.advanceTimersByTimeAsync(4000);
  expect(polled).toBe(1);
  expect(fetch).toHaveBeenLastCalledWith(
    '/api/preview-progress',
    expect.objectContaining({ signal: expect.any(AbortSignal) })
  );
  expect(grid.getByText('19,000 / 24,500 generated (77.6%)')).toBeTruthy();
  expect(grid.getByText('· 12 queued')).toBeTruthy();
  expect(grid.getByText('· 1 failed')).toBeTruthy();
  expect(grid.getByLabelText('Format').value).toBe('avif');

  await vi.advanceTimersByTimeAsync(3999);
  expect(polled).toBe(1);
  await vi.advanceTimersByTimeAsync(1);
  expect(polled).toBe(2);

  view.unmount();
  await vi.advanceTimersByTimeAsync(20000);
  expect(polled).toBe(2);
});

test('pauses polling while the page is hidden and refreshes when visible again', async () => {
  vi.useFakeTimers();
  let polled = 0;
  stubFetch(async (path) => {
    if (path === '/api/preview-progress') {
      polled += 1;
      return Response.json(previews());
    }
    return Response.json(previews());
  });
  render(PreviewSettings);
  await vi.advanceTimersByTimeAsync(0);

  Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true });
  document.dispatchEvent(new Event('visibilitychange'));
  await vi.advanceTimersByTimeAsync(12000);
  expect(polled).toBe(0);

  Object.defineProperty(document, 'visibilityState', { value: 'visible', configurable: true });
  document.dispatchEvent(new Event('visibilitychange'));
  await vi.advanceTimersByTimeAsync(0);
  expect(polled).toBe(1);
  await vi.advanceTimersByTimeAsync(4000);
  expect(polled).toBe(2);
});

test('aborts an in-flight progress poll on unmount and keeps the last snapshot after failures', async () => {
  vi.useFakeTimers();
  let polled = 0;
  let rejectPoll;
  let pendingSignal;
  stubFetch(async (path, options) => {
    if (path === '/api/preview-progress') {
      polled += 1;
      pendingSignal = options.signal;
      if (polled === 1) {
        return new Promise((_, reject) => {
          rejectPoll = reject;
        });
      }
      return new Promise(() => {});
    }
    return Response.json(previews());
  });
  const view = render(PreviewSettings);
  await vi.advanceTimersByTimeAsync(0);

  await vi.advanceTimersByTimeAsync(4000);
  expect(polled).toBe(1);
  rejectPoll(new Error('offline'));
  await vi.advanceTimersByTimeAsync(0);
  expect(screen.getByText('18,423 / 24,500 generated (75.2%)')).toBeTruthy();

  await vi.advanceTimersByTimeAsync(4000);
  expect(polled).toBe(2);
  expect(pendingSignal.aborted).toBe(false);
  view.unmount();
  expect(pendingSignal.aborted).toBe(true);
  await vi.advanceTimersByTimeAsync(10000);
  expect(polled).toBe(2);
});

test('shows initial load and save errors', async () => {
  stubFetch(async () => Response.json({ code: 'internal_error' }, { status: 500 }));
  const view = render(PreviewSettings);
  expect((await screen.findByRole('alert')).textContent).toContain('Internal error');
  view.unmount();

  vi.unstubAllGlobals();
  stubFetch(async (path, options) => {
    if (options?.method === 'POST') return Response.json({ code: 'invalid_preview_settings' }, { status: 400 });
    return Response.json(previews());
  });
  const user = userEvent.setup();
  const second = render(PreviewSettings);
  await screen.findByRole('group', { name: 'Grid thumbnails' });
  await user.click(screen.getByRole('button', { name: 'Save preview settings' }));
  await waitFor(() =>
    expect(screen.getByRole('alert').textContent).toContain('Choose a supported format and a quality from 1 to 100')
  );
  second.unmount();
});
