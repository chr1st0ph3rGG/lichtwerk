import { render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import App from '../src/App.svelte';
import { session } from '../src/api.svelte.js';
import { resetDirectories } from '../src/directoryState.svelte.js';
import { resetTagStore } from '../src/tagStore.svelte.js';
import { navigate } from '../src/router.svelte.js';

const siteA = {
  id: 5,
  name: 'Site A',
  namespace: 'site',
  description: null,
  source_path: null,
  manual_order: false,
  album_count: 1
};
const siteB = {
  id: 6,
  name: 'Site B',
  namespace: 'site',
  description: null,
  source_path: null,
  manual_order: false,
  album_count: 1
};
const person = {
  id: 11,
  name: 'Person B',
  namespace: 'person',
  album_count: 2,
  video_count: 0,
  image_count: 2
};
const albumA = {
  id: 3,
  name: 'Summer',
  namespace: 'album',
  source_path: 'Site A/Summer',
  site_id: 5,
  site_name: 'Site A',
  media_count: 150,
  video: null
};
const albumB = {
  id: 3,
  name: 'Summer',
  namespace: 'album',
  source_path: 'Site B/Summer',
  site_id: 6,
  site_name: 'Site B',
  media_count: 75,
  video: null
};
const detail = {
  id: 3,
  name: 'Summer',
  namespace: 'album',
  description: 'Shared album tag',
  source_path: null,
  manual_order: false,
  media_count: 225,
  site_ids: [5, 6],
  sites: [
    { id: 5, name: 'Site A' },
    { id: 6, name: 'Site B' }
  ]
};
const photoA = { id: 101, name: 'a.jpg', kind: 'image', version: 1, person_id: 11, album_id: 3 };
const photoA2 = { id: 102, name: 'a2.jpg', kind: 'image', version: 1, person_id: 11, album_id: 3 };
const photoB = { id: 201, name: 'b.jpg', kind: 'image', version: 1, person_id: 12, album_id: 3 };

const missing = () => Response.json({ code: 'not_found', error: 'Entry not found' }, { status: 404 });

beforeEach(() => {
  navigate('/media', { replace: true });
  resetDirectories();
  resetTagStore();
  session.status = 'loading';
});

afterEach(() => {
  vi.useRealTimers();
  Object.defineProperty(window, 'scrollY', { value: 0, configurable: true });
});

function mockApp({
  albumDetail = detail,
  overview = [albumA, albumB],
  personAlbums = [albumA, albumB],
  siteMedia = {}
} = {}) {
  const requests = [];
  const fetch = vi.fn(async (path, init = {}) => {
    const url = new URL(path, 'http://localhost');
    const { pathname, searchParams } = url;
    requests.push({ pathname, searchParams, init });
    if (pathname === '/api/session') {
      return Response.json({ authenticated: true, auth_required: true });
    }
    if (pathname === '/api/options') {
      return Response.json({ people: [person], tags: [], albums: [] });
    }
    if (pathname === '/api/status') {
      return Response.json({ state: 'done', setup_complete: true, source_online: true });
    }
    if (pathname === '/api/sites') {
      return Response.json({ items: [siteA, siteB], next: null });
    }
    if (pathname === '/api/tags/5') return Response.json(siteA);
    if (pathname === '/api/tags/6') return Response.json(siteB);
    if (pathname === '/api/tags/11') return Response.json(person);
    if (pathname === '/api/tags/9') {
      return Response.json({ id: 9, name: 'Shared', namespace: '', manual_order: false });
    }
    if (pathname === '/api/tags/3') {
      return Response.json({ ...detail, sites: undefined, site_ids: undefined });
    }
    let match = pathname.match(/^\/api\/sites\/(\d+)\/albums\/(\d+)$/);
    if (match) {
      const siteId = Number(match[1]);
      if (Number(match[2]) !== 3 || ![5, 6].includes(siteId)) return missing();
      return Response.json({
        ...albumDetail,
        media_count: siteId === 5 ? 150 : 75
      });
    }
    match = pathname.match(/^\/api\/sites\/(\d+)\/albums$/);
    if (match) {
      const siteId = Number(match[1]);
      if (siteId === 5) return Response.json({ items: [albumA], next: null });
      if (siteId === 6) return Response.json({ items: [albumB], next: null });
      return missing();
    }
    if (pathname === '/api/albums/3') return Response.json(albumDetail);
    if (pathname === '/api/albums') {
      if (searchParams.get('person')) {
        return Response.json({ items: personAlbums, next: null });
      }
      return Response.json({ items: overview, next: null });
    }
    if (/^\/api\/(sites\/\d+\/)?albums\/\d+\/(tags|previews)$/.test(pathname)) {
      if (pathname.endsWith('/previews')) return Response.json({ queued: 0 });
      return Response.json([]);
    }
    if (pathname === '/api/media') {
      if (searchParams.get('gallery') === '3') {
        const site = searchParams.get('site');
        if (site === '5') {
          if (searchParams.get('cursor') === 'more') {
            return Response.json({ items: [photoA2], next: null });
          }
          return Response.json({ items: [photoA], next: 'more' });
        }
        if (site === '6') return Response.json({ items: [photoB], next: null });
        if (site) return missing();
        return Response.json({ items: [photoA, photoB], next: null });
      }
      return Response.json({ items: siteMedia[searchParams.get('site')] ?? [photoA], next: null });
    }
    throw Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetch);
  return requests;
}

const button = (name) => screen.getByRole('button', { name, exact: true });
const mediaRequests = (requests) => requests.filter((entry) => entry.pathname === '/api/media');
const lastParams = (entry) => Object.fromEntries(entry.searchParams);

test('global album overview keeps same-id site albums separate and opens each site context', async () => {
  const requests = mockApp();
  const user = userEvent.setup();
  navigate('/albums', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Albums', exact: true });
  const cards = await screen.findAllByRole('button', { name: /Open Summer/ });
  expect(cards).toHaveLength(2);
  const cardA = cards.find((card) => within(card).queryByText('Site A'));
  const cardB = cards.find((card) => within(card).queryByText('Site B'));
  expect(cardA).toBeTruthy();
  expect(cardB).toBeTruthy();
  expect(within(cardA).getByRole('img', { name: '150 photos', exact: true })).toBeTruthy();
  expect(within(cardB).getByRole('img', { name: '75 photos', exact: true })).toBeTruthy();
  expect(cardA.querySelector('.site-name svg.lucide-globe')).toBeTruthy();
  expect(cardA.querySelector('.card-image .image-icon .icon-count')).toBeTruthy();
  expect(requests.some((entry) => entry.pathname === '/api/media')).toBe(false);

  await user.click(cardB);
  await screen.findByRole('heading', { name: 'Summer', exact: true });
  expect(location.pathname).toBe('/sites/6/albums/3');
  expect(await screen.findByRole('img', { name: '75 photos', exact: true })).toBeTruthy();
  expect(await screen.findByRole('button', { name: 'Open b.jpg', exact: true })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Open a.jpg', exact: true })).toBeNull();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '3', site: '6' });
  await waitFor(() => expect(requests.some((entry) => entry.pathname === '/api/sites/6/albums/3/previews')).toBe(true));
  expect(requests.some((entry) => entry.pathname === '/api/albums/3/previews')).toBe(false);

  history.back();
  await screen.findByRole('heading', { name: 'Albums', exact: true });
  expect(screen.getAllByRole('button', { name: /Open Summer/ })).toHaveLength(2);
  history.forward();
  await screen.findByRole('button', { name: 'Open b.jpg', exact: true });
  expect(screen.queryByRole('button', { name: 'Open a.jpg', exact: true })).toBeNull();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '3', site: '6' });
});

test('person profile lists resolved site albums and navigates directly to the canonical site album', async () => {
  const requests = mockApp();
  const user = userEvent.setup();
  navigate('/people/11', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Person B', exact: true });
  const cards = await screen.findAllByRole('button', { name: /Open Summer/ });
  expect(cards).toHaveLength(2);
  const cardB = cards.find((card) => within(card).queryByText('Site B'));
  expect(cardB).toBeTruthy();

  await user.click(cardB);
  await screen.findByRole('heading', { name: 'Summer', exact: true });
  expect(location.pathname).toBe('/sites/6/albums/3');
  expect(requests.some((entry) => entry.pathname === '/api/albums/3')).toBe(false);
  expect(await screen.findByRole('button', { name: 'Open b.jpg', exact: true })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Open a.jpg', exact: true })).toBeNull();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '3', site: '6' });

  history.back();
  await screen.findByRole('heading', { name: 'Person B', exact: true });
  const cardA = (await screen.findAllByRole('button', { name: /Open Summer/ })).find((card) =>
    within(card).queryByText('Site A')
  );
  await user.click(cardA);
  await screen.findByRole('heading', { name: 'Summer', exact: true });
  expect(location.pathname).toBe('/sites/5/albums/3');
  expect(await screen.findByRole('button', { name: 'Open a.jpg', exact: true })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Open b.jpg', exact: true })).toBeNull();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '3', site: '5' });
});

test('standalone album route asks for a site instead of combining media from multiple sites', async () => {
  const requests = mockApp();
  const user = userEvent.setup();
  navigate('/albums/3', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Choose a site', exact: true });
  expect(screen.getByRole('button', { name: 'Site A', exact: true })).toBeTruthy();
  const siteBButton = screen.getByRole('button', { name: 'Site B', exact: true });
  expect(mediaRequests(requests)).toHaveLength(0);

  await user.click(siteBButton);
  await screen.findByRole('heading', { name: 'Summer', exact: true });
  expect(location.pathname).toBe('/sites/6/albums/3');
  expect(await screen.findByRole('button', { name: 'Open b.jpg', exact: true })).toBeTruthy();
  expect(lastParams(mediaRequests(requests).at(-1))).toEqual({ gallery: '3', site: '6' });
});

test('standalone album route redirects to the only associated site', async () => {
  const requests = mockApp({
    albumDetail: {
      ...detail,
      media_count: 150,
      site_ids: [5],
      sites: [{ id: 5, name: 'Site A' }]
    }
  });
  navigate('/albums/3', { replace: true });
  render(App);

  await waitFor(() => expect(location.pathname).toBe('/sites/5/albums/3'));
  expect(await screen.findByRole('button', { name: 'Open a.jpg', exact: true })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Open b.jpg', exact: true })).toBeNull();
  const requestsToMedia = mediaRequests(requests);
  expect(requestsToMedia.length).toBeGreaterThan(0);
  for (const request of requestsToMedia) {
    expect(lastParams(request)).toEqual({ gallery: '3', site: '5' });
  }
});

test('an open album detail marks Albums in the sidebar instead of its site', async () => {
  mockApp();
  navigate('/sites/5/albums/3', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Summer', exact: true });
  const library = screen.getByRole('navigation', { name: 'Library' });
  const navButton = (name) => within(library).getByRole('button', { name, exact: true });
  expect(navButton('Albums').getAttribute('aria-current')).toBe('page');
  expect(navButton('Sites').getAttribute('aria-current')).toBeNull();

  navigate('/sites/5', { replace: true });
  await screen.findByRole('heading', { name: 'Site A', exact: true });
  expect(navButton('Sites').getAttribute('aria-current')).toBe('page');
  expect(navButton('Albums').getAttribute('aria-current')).toBeNull();
});

test('site album filters keep the site restriction and cursor pagination', async () => {
  const requests = mockApp();
  const user = userEvent.setup();
  navigate('/sites/5/albums/3?q=a&sort=name_desc&tags=9', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Summer', exact: true });
  await screen.findByRole('button', { name: 'Open a.jpg', exact: true });
  expect(lastParams(mediaRequests(requests)[0])).toEqual({
    gallery: '3',
    site: '5',
    q: 'a',
    sort: 'name_desc',
    tags: '9'
  });

  await user.click(button('Load more'));
  await screen.findByRole('button', { name: 'Open a2.jpg', exact: true });
  const requestsToMedia = mediaRequests(requests);
  expect(requestsToMedia).toHaveLength(2);
  expect(lastParams(requestsToMedia[1])).toEqual({
    gallery: '3',
    site: '5',
    q: 'a',
    sort: 'name_desc',
    tags: '9',
    cursor: 'more'
  });
  expect(screen.queryByRole('button', { name: 'Open b.jpg', exact: true })).toBeNull();
});
