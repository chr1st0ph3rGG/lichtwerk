import { expect, test } from 'vitest';
import { albumPath, route, navigate, patch, pagePath } from '../src/router.svelte.js';

test('parses views, nested paths, and filters while ignoring malformed segments', () => {
  navigate('/people/7/albums/3?view=media&kind=image&q=a+b&tags=1,x,2&person=9&sort=name_asc', { replace: true });
  expect(route).toMatchObject({
    page: 'people',
    person: 7,
    album: 3,
    legacy: true,
    view: 'media',
    kind: 'image',
    query: 'a b',
    tags: [1, 2],
    personFilter: 9,
    sort: 'name_asc'
  });
  navigate('/sites/5/albums/3?q=sun&sort=name_asc', { replace: true });
  expect(route).toMatchObject({
    page: 'sites',
    site: 5,
    album: 3,
    person: null,
    legacy: false,
    query: 'sun',
    sort: 'name_asc'
  });
  navigate('/sites/5', { replace: true });
  expect(route).toMatchObject({ page: 'sites', site: 5, album: null });
  navigate('/sites', { replace: true });
  expect(route).toMatchObject({ page: 'sites', site: null, album: null });
  navigate('/albums/abc', { replace: true });
  expect(route).toMatchObject({ page: 'albums', album: null });
  navigate('/tags/5?kind=audio&tags=', { replace: true });
  expect(route).toMatchObject({ page: 'tags', tag: 5, kind: '', tags: [] });
  navigate('/nowhere', { replace: true });
  expect(route.page).toBe('media');
  navigate('/', { replace: true });
  expect(route.page).toBe('media');
});

test('patches query parameters on the current entry', () => {
  navigate('/media', { replace: true });
  const before = history.length;
  patch({ kind: 'video', tags: [1, 2], person: 9, q: '' });
  expect(location.search).toBe('?kind=video&tags=1%2C2&person=9');
  patch({ kind: null, person: null });
  expect(location.search).toBe('?tags=1%2C2');
  expect(history.length).toBe(before);
});

test('builds nested site album paths and standalone album paths', () => {
  expect(pagePath({ page: 'albums', id: 3 })).toBe('/albums/3');
  expect(pagePath({ page: 'sites', id: 7, album: 3 })).toBe('/sites/7/albums/3');
  expect(pagePath({ page: 'sites', id: 7 })).toBe('/sites/7');
  expect(pagePath({ page: 'sites' })).toBe('/sites');
  expect(pagePath({ page: 'people' })).toBe('/people');
});

test('chooses canonical album paths without arbitrary site selection', () => {
  expect(albumPath({ id: 3, site_ids: [7] })).toBe('/sites/7/albums/3');
  expect(albumPath({ id: 3, site_ids: [] })).toBe('/albums/3');
  expect(albumPath({ id: 3, site_ids: [7, 8] })).toBe('/albums/3');
  expect(albumPath({ id: 3, site_ids: [7, 8] }, 8)).toBe('/sites/8/albums/3');
  expect(albumPath({ id: 3, site_ids: [7, 8] }, 9)).toBe('/albums/3');
});

test('pushes a history entry for a new view but not for the current one', () => {
  navigate('/media', { replace: true });
  const before = history.length;
  navigate('/media');
  expect(history.length).toBe(before);
  navigate('/tags');
  expect(history.length).toBe(before + 1);
  expect(location.pathname).toBe('/tags');
});
