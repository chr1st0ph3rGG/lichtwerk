import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import App from '../src/App.svelte';
import LabelEditor from '../src/LabelEditor.svelte';
import TagDirectory from '../src/TagDirectory.svelte';
import { session } from '../src/api.svelte.js';
import { resetDirectories } from '../src/directoryState.svelte.js';
import { resetTagStore, tagStore } from '../src/tagStore.svelte.js';
import { navigate } from '../src/router.svelte.js';

const alps = {
  id: 5,
  name: 'Alps',
  namespace: 'site',
  description: 'Mountain trips',
  source_path: null,
  manual_order: false,
  album_count: 1
};
const coast = {
  id: 6,
  name: 'Coast',
  namespace: 'site',
  description: null,
  source_path: null,
  manual_order: false,
  album_count: 1
};
const emptySite = {
  id: 7,
  name: 'Empty',
  namespace: 'site',
  description: null,
  source_path: null,
  manual_order: false,
  album_count: 0
};
const person = {
  id: 11,
  name: 'Ada',
  namespace: 'person',
  album_count: 1,
  video_count: 0,
  image_count: 2
};
const trip = { id: 3, name: 'Trip', namespace: 'album', source_path: 'Ada/Trip', media_count: 2 };
const autumn = { id: 4, name: 'Autumn', namespace: 'album', source_path: 'Ada/Autumn', media_count: 1 };
const photoOne = { id: 8, name: 'one.jpg', kind: 'image', version: 1, person_id: 11, album_id: 3 };
const photoTwo = { id: 7, name: 'two.jpg', kind: 'image', version: 2, person_id: 12, album_id: 3 };

const albumDetails = () => ({
  3: {
    id: 3,
    name: 'Trip',
    namespace: 'album',
    description: 'Notes',
    source_path: 'Ada/Trip',
    manual_order: false,
    media_count: 2,
    site_id: 5,
    site_name: 'Alps'
  },
  4: {
    id: 4,
    name: 'Autumn',
    namespace: 'album',
    description: null,
    source_path: 'Ada/Autumn',
    manual_order: false,
    media_count: 1,
    site_id: 7,
    site_name: 'Empty'
  }
});

const missing = () => Response.json({ code: 'not_found', error: 'Entry not found' }, { status: 404 });

beforeEach(() => {
  navigate('/media', { replace: true });
  resetDirectories();
  resetTagStore();
  session.status = 'loading';
  tagStore.options = { people: [person], tags: [], albums: [trip] };
});

afterEach(() => {
  vi.useRealTimers();
  Object.defineProperty(window, 'scrollY', { value: 0, configurable: true });
});

function mockApp({
  routes = {},
  sites = [alps, coast, emptySite],
  siteAlbums = { 5: [trip], 6: [trip], 7: [] },
  details = albumDetails(),
  tags = [alps, coast, emptySite, trip, autumn, person],
  media = null
} = {}) {
  const requests = [];
  const tagMap = new Map(tags.map((tag) => [tag.id, { manual_order: false, ...tag }]));
  const fetch = vi.fn(async (path, init = {}) => {
    const url = new URL(path, 'http://localhost');
    const { pathname, searchParams } = url;
    requests.push({ pathname, searchParams, init });
    const custom = routes[pathname];
    if (custom) return typeof custom === 'function' ? custom({ url, searchParams, init, requests }) : custom;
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
      return Response.json({ items: sites, next: null });
    }
    if (pathname === '/api/sites/albums') {
      return Response.json({ items: [], next: null });
    }
    let match = pathname.match(/^\/api\/sites\/(\d+)\/albums$/);
    if (match) {
      const siteId = Number(match[1]);
      if (!sites.some((site) => site.id === siteId)) return missing();
      return Response.json({ items: siteAlbums[siteId] ?? [], next: null });
    }
    match = pathname.match(/^\/api\/tags\/(\d+)$/);
    if (match) {
      const tag = tagMap.get(Number(match[1]));
      return tag ? Response.json(tag) : missing();
    }
    match = pathname.match(/^\/api\/albums\/(\d+)$/);
    if (match) {
      const detail = details[Number(match[1])];
      return detail ? Response.json(detail) : missing();
    }
    if (/^\/api\/albums\/\d+\/previews$/.test(pathname)) return Response.json({ queued: 0 });
    if (/^\/api\/albums\/\d+\/tags$/.test(pathname)) return Response.json([]);
    if (pathname === '/api/albums') {
      if (searchParams.get('person')) return Response.json({ items: [trip], next: null });
      return Response.json({ items: [trip, autumn], next: null });
    }
    if (pathname === '/api/media') {
      if (media) return typeof media === 'function' ? media({ searchParams, requests }) : media;
      if (searchParams.get('gallery') === '3') {
        return Response.json({ items: [photoOne, photoTwo], next: null });
      }
      return Response.json({ items: [photoOne], next: null });
    }
    throw Error(`Unexpected request ${path}`);
  });
  vi.stubGlobal('fetch', fetch);
  return requests;
}

const button = (name) => screen.getByRole('button', { name, exact: true });

test('opens the Sites directory from the main navigation and renders site cards with counts', async () => {
  const requests = mockApp();
  const user = userEvent.setup();
  render(App);

  const library = await screen.findByRole('navigation', { name: 'Library' });
  expect(screen.queryByRole('navigation', { name: 'Tags' })).toBeNull();
  await user.click(within(library).getByRole('button', { name: 'Sites', exact: true }));
  await screen.findByRole('heading', { name: 'Sites', exact: true });
  expect(location.pathname).toBe('/sites');

  const alpsCard = await screen.findByRole('button', { name: /Alps/ });
  expect(within(alpsCard).getByRole('img', { name: '1 album', exact: true })).toBeTruthy();
  expect(alpsCard.querySelector('.tag-thumbnail')).toBeTruthy();
  const emptyCard = screen.getByRole('button', { name: /Empty/ });
  expect(within(emptyCard).getByRole('img', { name: '0 albums', exact: true })).toBeTruthy();
  expect(emptyCard.querySelector('.tag-thumbnail svg')).toBeTruthy();
  expect(requests.some((entry) => entry.pathname === '/api/sites')).toBe(true);
  expect(requests.some((entry) => entry.pathname === '/api/tags' && entry.searchParams.get('scope') === 'site')).toBe(
    false
  );

  const mediaRequests = requests.filter((entry) => entry.pathname === '/api/media').length;
  await user.click(alpsCard);
  await screen.findByRole('heading', { name: 'Alps', exact: true });
  expect(location.pathname).toBe('/sites/5');
  await screen.findByRole('button', { name: /Open Trip/ });
  expect(requests.some((entry) => entry.pathname === '/api/sites/5/albums')).toBe(true);
  expect(requests.filter((entry) => entry.pathname === '/api/media')).toHaveLength(mediaRequests);
  expect(screen.queryByRole('button', { name: /Open one\.jpg/ })).toBeNull();
});

test('site directory searches, sorts, paginates, and shows an empty state', async () => {
  const requests = [];
  const fetch = vi.fn(async (path) => {
    const { searchParams } = new URL(path, 'http://localhost');
    const params = Object.fromEntries(searchParams);
    requests.push(params);
    if (params.q === 'missing') return Response.json({ items: [], next: null });
    if (params.cursor === 'more') return Response.json({ items: [coast], next: null });
    if (params.q === 'co') return Response.json({ items: [coast], next: null });
    if (params.sort === 'name_desc') return Response.json({ items: [emptySite, coast, alps], next: null });
    return Response.json({ items: [alps], next: 'more' });
  });
  vi.stubGlobal('fetch', fetch);
  render(TagDirectory, {
    props: { revision: 0, scanRevision: 0, sitesOnly: true }
  });

  const card = await screen.findByRole('button', { name: /Alps/ });
  expect(within(card).getByRole('img', { name: '1 album', exact: true })).toBeTruthy();
  expect(screen.getByRole('searchbox', { name: 'Search sites' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Create tag' })).toBeNull();
  expect(screen.queryByRole('group', { name: 'Filter people by first letter' })).toBeNull();
  expect(screen.queryByRole('group', { name: 'Filter tag directory' })).toBeNull();

  await fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
  expect(await screen.findByText('Coast')).toBeTruthy();
  expect(requests.at(-1).cursor).toBe('more');

  await fireEvent.change(screen.getByLabelText('Sort by'), { target: { value: 'name_desc' } });
  await waitFor(() => expect(requests.some((entry) => entry.sort === 'name_desc')).toBe(true));
  expect(await screen.findByText('Empty')).toBeTruthy();

  const search = screen.getByRole('searchbox', { name: 'Search sites' });
  await fireEvent.input(search, { target: { value: 'missing' } });
  await waitFor(() => expect(requests.some((entry) => entry.q === 'missing')).toBe(true));
  expect(await screen.findByText('No matching entries.')).toBeTruthy();
});

test('shows an empty site album view without requesting media', async () => {
  const requests = mockApp();
  navigate('/sites/7', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Empty', exact: true });
  await screen.findByRole('heading', { name: 'No albums found', exact: true });
  expect(requests.some((entry) => entry.pathname === '/api/sites/7/albums')).toBe(true);
  expect(requests.some((entry) => entry.pathname === '/api/media')).toBe(false);
});

test('album links use the concrete album route and keep every album photo across reloads', async () => {
  const requests = mockApp();
  navigate('/albums/3', { replace: true });
  const view = render(App);

  await screen.findByRole('heading', { name: 'Trip', exact: true });
  await screen.findByRole('button', { name: 'Open one.jpg', exact: true });
  expect(screen.getByRole('button', { name: 'Open two.jpg', exact: true })).toBeTruthy();
  expect(requests.some((entry) => entry.pathname === '/api/albums/3')).toBe(true);
  const mediaRequests = requests.filter((entry) => entry.pathname === '/api/media');
  expect(mediaRequests).toHaveLength(1);
  expect(Object.fromEntries(mediaRequests[0].searchParams)).toEqual({ gallery: '3' });
  await waitFor(() => expect(requests.some((entry) => entry.pathname === '/api/albums/3/previews')).toBe(true));

  view.unmount();
  render(App);
  await screen.findByRole('heading', { name: 'Trip', exact: true });
  await screen.findByRole('button', { name: 'Open two.jpg', exact: true });
  await waitFor(() => {
    expect(requests.filter((entry) => entry.pathname === '/api/media')).toHaveLength(2);
  });
});

test('site detail album cards open the concrete album route and load all album media', async () => {
  const requests = mockApp();
  navigate('/sites/5', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Alps', exact: true });
  const albumCard = await screen.findByRole('button', { name: /Open Trip/ });
  expect(within(albumCard).getByRole('img', { name: '2 photos', exact: true })).toBeTruthy();
  expect(requests.some((entry) => entry.pathname === '/api/albums/3')).toBe(false);

  await fireEvent.click(albumCard);
  await screen.findByRole('heading', { name: 'Trip', exact: true });
  expect(location.pathname).toBe('/albums/3');
  await screen.findByRole('button', { name: 'Open one.jpg', exact: true });
  expect(screen.getByRole('button', { name: 'Open two.jpg', exact: true })).toBeTruthy();
  expect(requests.some((entry) => entry.pathname === '/api/albums/3')).toBe(true);
  expect(requests.some((entry) => entry.pathname === '/api/sites/5/albums/3')).toBe(false);
});

test('missing albums and sites show not found and do not load media', async () => {
  const requests = mockApp();
  navigate('/albums/999', { replace: true });
  const first = render(App);

  await screen.findByRole('heading', { name: 'Entry not found', exact: true });
  expect(requests.some((entry) => entry.pathname === '/api/media')).toBe(false);
  expect(requests.some((entry) => entry.pathname.endsWith('/previews'))).toBe(false);
  await fireEvent.click(button('All albums'));
  await screen.findByRole('heading', { name: 'Albums', exact: true });
  first.unmount();

  const secondRequests = mockApp();
  navigate('/albums/4', { replace: true });
  const second = render(App);
  await screen.findByRole('heading', { name: 'Autumn', exact: true });
  expect(location.pathname).toBe('/albums/4');
  expect(secondRequests.some((entry) => entry.pathname === '/api/albums/4')).toBe(true);
  second.unmount();

  const thirdRequests = mockApp();
  navigate('/sites/99', { replace: true });
  const third = render(App);
  await screen.findByRole('heading', { name: 'Entry not found', exact: true });
  expect(thirdRequests.some((entry) => entry.pathname === '/api/sites/99/albums')).toBe(false);
  expect(thirdRequests.some((entry) => entry.pathname === '/api/media')).toBe(false);
  const missingSection = screen.getByRole('heading', { name: 'Entry not found', exact: true }).closest('section');
  await fireEvent.click(within(missingSection).getByRole('button', { name: 'Sites', exact: true }));
  await screen.findByRole('heading', { name: 'Sites', exact: true });
  third.unmount();

  const fourthRequests = mockApp();
  navigate('/sites/3', { replace: true });
  render(App);
  await screen.findByRole('heading', { name: 'Entry not found', exact: true });
  expect(fourthRequests.some((entry) => entry.pathname === '/api/sites/3/albums')).toBe(false);
});

test('album navigation from a person profile opens the concrete album route', async () => {
  resetDirectories();
  resetTagStore();
  tagStore.options = { people: [person], tags: [], albums: [trip] };
  session.status = 'loading';
  navigate('/people/11', { replace: true });
  mockApp();
  const view = render(App);
  await screen.findByRole('heading', { name: 'Ada', exact: true });
  const albumCard = await screen.findByRole('button', { name: /Open Trip/ });
  await fireEvent.click(albumCard);
  await screen.findByRole('heading', { name: 'Trip', exact: true });
  expect(location.pathname).toBe('/albums/3');
  view.unmount();
});

test('legacy person-scoped album URLs are replaced with the concrete album route', async () => {
  resetDirectories();
  resetTagStore();
  tagStore.options = { people: [person], tags: [], albums: [trip] };
  session.status = 'loading';
  navigate('/people/11/albums/3', { replace: true });
  mockApp();
  const view = render(App);
  await screen.findByRole('heading', { name: 'Trip', exact: true });
  expect(location.pathname).toBe('/albums/3');
  view.unmount();
});

test('tag galleries reorder media and restore the automatic order through the tag endpoint', async () => {
  const requests = mockApp({
    routes: {
      '/api/tags/9': () => Response.json({ id: 9, name: 'Shared', namespace: '', manual_order: false }),
      '/api/tags/9/order': ({ init }) =>
        Response.json({
          id: 9,
          name: 'Shared',
          namespace: '',
          manual_order: init.body !== '{}'
        })
    }
  });
  const user = userEvent.setup();
  navigate('/tags/9', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Shared', exact: true });
  await screen.findByRole('button', { name: 'Open one.jpg', exact: true });
  await user.click(button('Reorder media'));
  await user.click(await screen.findByRole('button', { name: 'Move one.jpg earlier' }));
  await waitFor(() => {
    const order = requests.filter((entry) => entry.pathname === '/api/tags/9/order');
    expect(order).toHaveLength(1);
    expect(JSON.parse(order[0].init.body)).toEqual({ media_id: photoOne.id, direction: -1 });
  });
  await user.click(await screen.findByRole('button', { name: 'Restore automatic order' }));
  await waitFor(() => {
    const order = requests.filter((entry) => entry.pathname === '/api/tags/9/order');
    expect(order).toHaveLength(2);
    expect(JSON.parse(order[1].init.body)).toEqual({});
  });
});

test('clicking a site tag opens its dedicated view instead of the generic tag page', async () => {
  const requests = mockApp({
    routes: {
      '/api/albums/3/tags': () => Response.json([{ namespace: 'site', tags: [alps] }])
    }
  });
  navigate('/albums/3', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Trip', exact: true });
  const siteChip = await screen.findByRole('button', { name: 'Site Alps' });
  await fireEvent.click(siteChip);
  await screen.findByRole('heading', { name: 'Alps', exact: true });
  expect(location.pathname).toBe('/sites/5');
  expect(requests.some((entry) => entry.pathname === '/api/tags/5' && entry.init.method !== 'POST')).toBe(false);
  await screen.findByRole('button', { name: /Open Trip/ });
});

test('site tag chips in the label editor navigate to the site detail view', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path) => {
      if (path === '/api/asset/8/label') {
        return Response.json({
          inferred_person: null,
          people: [],
          tags: [{ id: alps.id, name: alps.name, namespace: 'site', imported: false }]
        });
      }
      throw Error(`Unexpected request ${path}`);
    })
  );
  navigate('/media', { replace: true });
  render(LabelEditor, { props: { target: 'asset', id: 8 } });

  const chip = await screen.findByRole('button', { name: 'Site Alps' });
  await fireEvent.click(chip);
  expect(location.pathname).toBe('/sites/5');
});

test('selecting a site tag as a filter stays in the gallery and keeps generic tag filtering', async () => {
  const requests = mockApp({
    routes: {
      '/api/options': () => Response.json({ people: [person], tags: [alps], albums: [] })
    }
  });
  const user = userEvent.setup();
  render(App);

  await screen.findByRole('heading', { name: 'All media', exact: true });
  await user.click(button('Filters'));
  const filterPanel = document.querySelector('.filter-panel');
  await user.click(within(filterPanel).getByRole('button', { name: 'Site Alps' }));
  expect(location.pathname).toBe('/media');
  expect(location.search).toBe('?tags=5');
  await waitFor(() => {
    const media = requests.filter((entry) => entry.pathname === '/api/media').at(-1);
    expect(media.searchParams.get('tags')).toBe('5');
  });
  expect(requests.some((entry) => entry.pathname === '/api/sites/5/albums')).toBe(false);
});

test('browser back and forward restore routes, loaded gallery pages, and scroll position', async () => {
  const requests = mockApp({
    media: ({ searchParams }) => {
      if (searchParams.get('cursor') === 'more') {
        return Response.json({ items: [photoTwo], next: null });
      }
      return Response.json({ items: [photoOne], next: 'more' });
    }
  });
  const user = userEvent.setup();
  const scrollTo = vi.spyOn(window, 'scrollTo');
  render(App);

  await screen.findByRole('button', { name: 'Open one.jpg', exact: true });
  await user.click(button('Load more'));
  await screen.findByRole('button', { name: 'Open two.jpg', exact: true });
  const loadedMediaRequests = requests.filter((entry) => entry.pathname === '/api/media').length;

  Object.defineProperty(window, 'scrollY', { value: 240, configurable: true });
  const library = screen.getByRole('navigation', { name: 'Library' });
  await user.click(within(library).getByRole('button', { name: 'Albums', exact: true }));
  await screen.findByRole('heading', { name: 'Albums', exact: true });
  await screen.findByRole('button', { name: /Open Trip/ });
  expect(location.pathname).toBe('/albums');

  scrollTo.mockClear();
  history.back();
  await screen.findByRole('heading', { name: 'All media', exact: true });
  expect(location.pathname).toBe('/media');
  expect(screen.getByRole('button', { name: 'Open one.jpg', exact: true })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Open two.jpg', exact: true })).toBeTruthy();
  expect(requests.filter((entry) => entry.pathname === '/api/media')).toHaveLength(loadedMediaRequests);
  await waitFor(() => expect(scrollTo).toHaveBeenCalledWith(0, 240));

  history.forward();
  await screen.findByRole('heading', { name: 'Albums', exact: true });
  expect(location.pathname).toBe('/albums');
  expect(await screen.findByRole('button', { name: /Open Trip/ })).toBeTruthy();
});

test('browser back restores the sites overview search, sort, loaded pages, and scroll position', async () => {
  const requests = mockApp({
    routes: {
      '/api/sites': ({ searchParams }) => {
        if (searchParams.get('cursor') === 'more') {
          return Response.json({ items: [coast], next: null });
        }
        if (searchParams.get('q') === 'al') {
          return Response.json({ items: [alps], next: 'more' });
        }
        return Response.json({ items: [alps, coast, emptySite], next: null });
      }
    }
  });
  const user = userEvent.setup();
  const scrollTo = vi.spyOn(window, 'scrollTo');
  navigate('/sites', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Sites', exact: true });
  const search = await screen.findByRole('searchbox', { name: 'Search sites' });
  await user.type(search, 'al');
  await waitFor(() => expect(requests.some((entry) => entry.searchParams.get('q') === 'al')).toBe(true));
  await fireEvent.change(screen.getByLabelText('Sort by'), { target: { value: 'name_desc' } });
  await waitFor(() => expect(requests.some((entry) => entry.searchParams.get('sort') === 'name_desc')).toBe(true));
  await user.click(await screen.findByRole('button', { name: 'Load more' }));
  expect(await screen.findByRole('button', { name: /Coast/ })).toBeTruthy();

  Object.defineProperty(window, 'scrollY', { value: 360, configurable: true });
  await user.click(screen.getByRole('button', { name: /Alps/ }));
  await screen.findByRole('heading', { name: 'Alps', exact: true });

  scrollTo.mockClear();
  history.back();
  await screen.findByRole('heading', { name: 'Sites', exact: true });
  expect(screen.getByRole('searchbox', { name: 'Search sites' }).value).toBe('al');
  expect(screen.getByLabelText('Sort by').value).toBe('name_desc');
  expect(screen.getByRole('button', { name: /Coast/ })).toBeTruthy();
  await waitFor(() => expect(scrollTo).toHaveBeenCalledWith(0, 360));
});
