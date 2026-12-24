import { fireEvent, render, screen, within } from '@testing-library/svelte';
import { afterEach, expect, test, vi } from 'vitest';
import ImportPage from '../src/ImportPage.svelte';

const previewSettings = {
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
  persistent_bytes: 0,
  large_bytes: 0,
  progress: {
    grid: { generated: 0, missing: 0, total: 0, queued: 0, failed: 0, percent: 0 },
    large: { generated: 0, missing: 0, total: 0, queued: 0, failed: 0, percent: 0 }
  }
};

function stubPreviewSettings() {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json(previewSettings))
  );
}

afterEach(() => vi.unstubAllGlobals());

test('shows scan errors, skipped folders, offline source, rebuild state, and retries preview failures', async () => {
  stubPreviewSettings();
  const retry = vi.fn();
  const { container } = render(ImportPage, {
    props: {
      scan: {
        state: 'failed',
        source_online: false,
        files: 2,
        directories: 1,
        rebuild: true,
        error: 'Disk read failed',
        skipped: [
          { path: '', error: 'Permission denied' },
          { path: '/media/private', error: 'Unreadable' }
        ]
      },
      monitor: {
        failures: [
          ['same.jpg', 'grid', 'Preview timeout'],
          ['same.jpg', 'grid', 'Broken image']
        ],
        retry
      }
    }
  });

  expect(screen.getByRole('heading', { name: 'Media source' })).toBeTruthy();
  expect(screen.getByText('Source unavailable')).toBeTruthy();
  expect(screen.getByText('2 items')).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Rebuild catalog' })).toBeTruthy();
  expect(screen.getByText('Scan failed')).toBeTruthy();
  expect(screen.getByText('1 directory scanned')).toBeTruthy();
  expect(screen.getByRole('alert').textContent).toContain('Disk read failed');

  const skippedSection = screen.getByRole('heading', { name: 'Skipped folders' }).closest('section');
  const skippedEntries = within(skippedSection).getAllByRole('listitem');
  expect(skippedEntries).toHaveLength(2);
  expect(within(skippedEntries[0]).getByText('/')).toBeTruthy();
  expect(skippedEntries[0].textContent).toContain('Permission denied');
  expect(within(skippedEntries[1]).getByText('/media/private')).toBeTruthy();
  expect(skippedEntries[1].textContent).toContain('Unreadable');

  const failuresSection = screen.getByRole('heading', { name: 'Preview failures' }).closest('section');
  const failureEntries = within(failuresSection).getAllByRole('listitem');
  expect(failureEntries).toHaveLength(2);
  expect(within(failureEntries[0]).getByText('same.jpg')).toBeTruthy();
  expect(failureEntries[0].textContent).toContain('Preview timeout');
  expect(failureEntries[1].textContent).toContain('Broken image');

  await fireEvent.click(within(failuresSection).getByRole('button', { name: 'Retry' }));
  expect(retry).toHaveBeenCalledOnce();
  expect(container.querySelectorAll('.failures')).toHaveLength(2);
});

test('renders idle defaults before a scan has started', () => {
  stubPreviewSettings();
  render(ImportPage, {
    props: {
      scan: undefined,
      monitor: { failures: [], retry: vi.fn() }
    }
  });

  expect(screen.getByText('Source unavailable')).toBeTruthy();
  expect(screen.getByText('0 items')).toBeTruthy();
  expect(screen.getByRole('heading', { name: 'Last scan' })).toBeTruthy();
  expect(screen.getByText('No scan started')).toBeTruthy();
  expect(screen.getByText('0 directories scanned')).toBeTruthy();
  expect(screen.queryByRole('heading', { name: 'Skipped folders' })).toBeNull();
  expect(screen.getByText('No failed previews.')).toBeTruthy();
});
