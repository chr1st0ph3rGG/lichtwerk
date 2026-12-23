import { render, screen, within, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import PerformanceDiagnostics from '../src/PerformanceDiagnostics.svelte';
import { diagnosticRoute, recentTimings, recordTiming } from '../src/performance.js';

afterEach(() => vi.unstubAllGlobals());

test('classifies catalog requests without retaining private query parameters or ids', () => {
  expect(diagnosticRoute('/sites/123/albums?sort=date_desc&q=private&cursor=secret')).toEqual({
    route: 'siteAlbums',
    sort: 'date_desc',
    page: 'next'
  });
  expect(diagnosticRoute('/albums?sort=private')).toEqual({ route: 'albums', sort: 'default', page: 'first' });
  expect(diagnosticRoute('/tags?scope=person')?.route).toBe('people');
  expect(diagnosticRoute('/tags')?.route).toBe('tags');
  expect(diagnosticRoute('/media?gallery=123')?.route).toBe('albumMedia');
  expect(diagnosticRoute('/media')?.route).toBe('media');
  expect(diagnosticRoute('/sites')?.route).toBe('sites');
  expect(diagnosticRoute('/tags/123/cover')).toBeNull();
});

test('bounds history and handles missing or invalid timing values', () => {
  const route = diagnosticRoute('/albums');
  for (let i = 0; i < 13; i++) recordTiming(route, i, 200, 'server;dur=1, pool;dur=-1, db;dur=invalid');
  expect(recentTimings()).toHaveLength(12);
  expect(recentTimings()[0]).toMatchObject({ browser: 12, server: 1, pool: null, db: null });
});

test('runs read-only first-page checks and displays browser, pool and query timings', async () => {
  const user = userEvent.setup();
  vi.stubGlobal(
    'fetch',
    vi.fn(async () =>
      Response.json(
        { items: [], next: null },
        { headers: { 'server-timing': 'server;dur=31000, pool;dur=4, db;dur=30000' } }
      )
    )
  );
  render(PerformanceDiagnostics);
  const section = screen.getByRole('region', { name: 'Performance diagnostics' });
  await user.click(within(section).getByRole('button', { name: 'Run checks' }));
  await waitFor(() => expect(fetch).toHaveBeenCalledTimes(4));
  await waitFor(() => expect(within(section).getByRole('button', { name: 'Run checks' }).disabled).toBe(false));
  expect(fetch.mock.calls.map(([path]) => path)).toEqual([
    '/api/albums',
    '/api/tags?scope=person',
    '/api/sites',
    '/api/media'
  ]);
  const values = (label) => {
    const terms = within(section).getAllByText(label);
    return terms.map((term) => term.nextElementSibling.textContent);
  };
  expect(values('DB query').slice(0, 4)).toEqual(Array(4).fill('30.00 s'));
  expect(values('Pool wait').slice(0, 4)).toEqual(Array(4).fill('4 ms'));
});
