import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import App from '../src/App.svelte';
import { session } from '../src/api.svelte.js';
import { peopleDirectory, resetDirectories, tagDirectory } from '../src/directoryState.svelte.js';
import { navigate } from '../src/router.svelte.js';
import { resetTagStore, tagStore } from '../src/tagStore.svelte.js';

const imageA = { id: 8, name: 'first.jpg', kind: 'image', version: 1 };
const imageB = { id: 7, name: 'second.jpg', kind: 'image', version: 2 };
const imageC = { id: 6, name: 'third.jpg', kind: 'image', version: 1 };
const site = { id: 5, name: 'Alps', namespace: 'site', manual_order: false, album_count: 1 };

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

const emptyLabels = { inferred_person: null, people: [], tags: [] };
const missing = () => Response.json({ code: 'not_found' }, { status: 404 });

beforeEach(() => {
  navigate('/media', { replace: true });
  resetDirectories();
  resetTagStore();
  session.status = 'loading';
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Object.defineProperty(window, 'scrollY', { value: 0, configurable: true });
});

function mockApp({
  status = { id: 1, state: 'done', setup_complete: true, source_online: true },
  routes = {},
  media = () => ({ items: [], next: null }),
  logout = () => Response.json({})
} = {}) {
  const requests = [];
  let currentStatus = status;
  const setStatus = (next) => {
    currentStatus = next;
  };
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path, init = {}) => {
      const url = new URL(path, 'http://localhost');
      const { pathname, searchParams } = url;
      const request = { path, pathname, searchParams, init };
      requests.push(request);
      const custom = routes[pathname];
      if (typeof custom === 'function') {
        const result = await custom({ pathname, searchParams, init, requests, request, setStatus });
        if (result !== undefined) return result;
      }
      if (pathname === '/api/session') return Response.json({ authenticated: true, auth_required: true });
      if (pathname === '/api/options') return Response.json({ people: [], tags: [], albums: [] });
      if (pathname === '/api/status') return Response.json(currentStatus);
      if (pathname === '/api/failures') return Response.json([]);
      if (pathname === '/api/logout') return logout(request);
      if (pathname === '/api/preview-settings') return Response.json(previewSettings);
      if (pathname === '/api/preview-progress') {
        return Response.json({
          persistent_bytes: 0,
          large_bytes: 0,
          progress: previewSettings.progress
        });
      }
      if (pathname === '/api/tags' && init.method === 'POST') {
        return Response.json({
          id: 55,
          name: 'Sea',
          namespace: 'theme',
          description: null,
          source_path: null,
          manual_order: false
        });
      }
      if (pathname === '/api/tags') return Response.json({ items: [], next: null });
      if (pathname === '/api/albums') return Response.json({ items: [], next: null });
      if (pathname === '/api/media') {
        const result = await media({ searchParams, requests });
        return result instanceof Response ? result : Response.json(result);
      }
      if (/^\/api\/(asset|album)\/\d+\/label$/.test(pathname)) return Response.json(emptyLabels);
      if (/^\/api\/albums\/\d+\/tags$/.test(pathname)) return Response.json([]);
      if (/^\/api\/albums\/\d+\/previews$/.test(pathname)) return Response.json({ queued: 0 });
      if (/^\/api\/tags\/\d+$/.test(pathname)) return missing();
      throw Error(`Unexpected request ${path}`);
    })
  );
  return { requests, setStatus };
}

const button = (name) => screen.getByRole('button', { name, exact: true });

test('shows the login screen with the session error when the session check fails', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json({ error: 'Service unavailable' }, { status: 503 }))
  );
  render(App);

  expect(await screen.findByLabelText('Password')).toBeTruthy();
  expect((await screen.findByRole('alert')).textContent).toBe('Service unavailable');
});

test('signs out from the header and reports a logout failure', async () => {
  const { requests } = mockApp();
  const user = userEvent.setup();
  const first = render(App);
  await screen.findByRole('heading', { name: 'All media' });

  await user.click(screen.getByRole('button', { name: 'Sign out' }));
  expect(await screen.findByLabelText('Password')).toBeTruthy();
  const logout = requests.find((request) => request.pathname === '/api/logout');
  expect(logout.init.method).toBe('POST');
  expect(logout.init.body).toBe('{}');
  expect(logout.init.headers['X-Gallery-Request']).toBe('1');
  first.unmount();

  vi.unstubAllGlobals();
  resetTagStore();
  session.status = 'loading';
  navigate('/media', { replace: true });
  mockApp({
    logout: () => Response.json({ error: 'Logout failed' }, { status: 503 })
  });
  const second = render(App);
  await screen.findByRole('heading', { name: 'All media' });

  await userEvent.setup().click(screen.getByRole('button', { name: 'Sign out' }));
  expect((await screen.findByRole('alert')).textContent).toContain('Logout failed');
  expect(within(second.container).getByRole('heading', { name: 'All media' })).toBeTruthy();
});

test('resets cached tags and directories after a completed rebuild', async () => {
  tagStore.known = { 5: site };
  peopleDirectory.query = 'Ada';
  tagDirectory.query = 'Trip';
  tagDirectory.scroll = 120;
  let rebuildBody = null;
  let failOptions = false;
  const { requests } = mockApp({
    routes: {
      '/api/options': () =>
        failOptions
          ? Response.json({ error: 'Options unavailable' }, { status: 503 })
          : Response.json({ people: [], tags: [], albums: [] }),
      '/api/scan/rebuild': ({ init, setStatus }) => {
        rebuildBody = JSON.parse(init.body);
        failOptions = true;
        setStatus({ id: 2, state: 'done', setup_complete: true, source_online: true, rebuild: true });
        return Response.json({ id: 2 });
      }
    }
  });
  navigate('/import', { replace: true });
  const user = userEvent.setup();
  render(App);

  await screen.findAllByText('Scan complete');
  await user.click(button('Rebuild catalog'));
  const dialog = screen.getByRole('dialog', { name: 'Rebuild catalog' });
  await user.click(within(dialog).getByRole('button', { name: 'Continue to confirmation' }));
  await user.type(within(dialog).getByRole('textbox', { name: 'Type REBUILD to confirm' }), 'REBUILD');
  await user.click(within(dialog).getByRole('button', { name: 'Erase and rebuild catalog' }));

  await waitFor(() => expect(tagStore.known).toEqual({}));
  expect(rebuildBody).toEqual({ confirmed: true, confirmation: 'REBUILD' });
  expect(peopleDirectory.query).toBe('');
  expect(tagDirectory.query).toBe('');
  expect(tagDirectory.scroll).toBeNull();
  expect((await screen.findByRole('alert')).textContent).toContain('Options unavailable');
  await waitFor(() => expect(requests.some((entry) => entry.pathname === '/api/status')).toBe(true));
});

test('drops an unknown person filter and shows the error', async () => {
  const { requests } = mockApp({
    routes: {
      '/api/tags/98': missing
    }
  });
  navigate('/media?person=98', { replace: true });
  render(App);

  expect((await screen.findByRole('alert')).textContent).toContain('Entry not found');
  await waitFor(() => expect(location.search).toBe(''));
  await waitFor(() => {
    const media = requests.filter((entry) => entry.pathname === '/api/media');
    expect(media.length).toBeGreaterThan(0);
    expect(media.at(-1).searchParams.get('person')).toBeNull();
  });
});

test('drops an unknown tag filter and shows the error', async () => {
  const { requests } = mockApp({
    routes: {
      '/api/tags/99': missing
    }
  });
  navigate('/media?tags=99', { replace: true });
  render(App);

  expect((await screen.findByRole('alert')).textContent).toContain('Entry not found');
  await waitFor(() => expect(location.search).toBe(''));
  await waitFor(() => {
    const media = requests.filter((entry) => entry.pathname === '/api/media');
    expect(media.length).toBeGreaterThan(0);
    expect(media.at(-1).searchParams.get('tags')).toBeNull();
  });
});

test('steps through the media viewer, loads the next page, and closes it', async () => {
  const { requests } = mockApp({
    media: ({ searchParams }) =>
      searchParams.get('cursor') === 'more'
        ? { items: [imageC], next: null }
        : { items: [imageA, imageB], next: 'more' }
  });
  const user = userEvent.setup();
  render(App);
  await screen.findByRole('heading', { name: 'All media' });

  await user.click(await screen.findByRole('button', { name: 'Open first.jpg' }));
  const dialog = await screen.findByRole('dialog');
  expect(within(dialog).getByRole('heading', { name: 'first' })).toBeTruthy();

  await fireEvent.click(button('Next media'));
  await waitFor(() => expect(within(dialog).getByRole('heading', { name: 'second' })).toBeTruthy());
  await fireEvent.click(button('Previous media'));
  await waitFor(() => expect(within(dialog).getByRole('heading', { name: 'first' })).toBeTruthy());
  await fireEvent.click(button('Next media'));
  await waitFor(() => expect(within(dialog).getByRole('heading', { name: 'second' })).toBeTruthy());
  await fireEvent.click(button('Next media'));
  await waitFor(() => expect(within(dialog).getByRole('heading', { name: 'third' })).toBeTruthy());

  const mediaRequests = requests.filter((entry) => entry.pathname === '/api/media');
  expect(mediaRequests).toHaveLength(2);
  expect(mediaRequests[1].searchParams.get('cursor')).toBe('more');

  await fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});

test('ignores viewer steps while loading and stays closed when the viewer closes during a page load', async () => {
  let resolveMore;
  let moreStarted;
  const started = new Promise((resolve) => {
    moreStarted = resolve;
  });
  const { requests } = mockApp({
    media: async ({ searchParams }) => {
      if (searchParams.get('cursor') === 'more') {
        moreStarted();
        return new Promise((resolve) => {
          resolveMore = () => resolve(Response.json({ items: [imageC], next: null }));
        });
      }
      return { items: [imageA, imageB], next: 'more' };
    }
  });
  const user = userEvent.setup();
  render(App);
  await screen.findByRole('heading', { name: 'All media' });

  await user.click(await screen.findByRole('button', { name: 'Open first.jpg' }));
  const dialog = await screen.findByRole('dialog');
  await fireEvent.click(button('Next media'));
  await waitFor(() => expect(within(dialog).getByRole('heading', { name: 'second' })).toBeTruthy());

  fireEvent.click(button('Next media'));
  await started;
  fireEvent.click(button('Next media'));
  await fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());

  resolveMore();
  await waitFor(() => expect(requests.filter((entry) => entry.pathname === '/api/media')).toHaveLength(2));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  expect(screen.getByRole('heading', { name: 'All media' })).toBeTruthy();
});

test('creates a tag from the directory and opens its tag page', async () => {
  let failOptions = false;
  const { requests } = mockApp({
    routes: {
      '/api/options': () =>
        failOptions
          ? Response.json({ error: 'Options unavailable' }, { status: 503 })
          : Response.json({ people: [], tags: [], albums: [] }),
      '/api/tags': ({ init }) => {
        if (init.method === 'POST') {
          failOptions = true;
          return Response.json({
            id: 55,
            name: 'Sea',
            namespace: 'theme',
            description: null,
            source_path: null,
            manual_order: false
          });
        }
        return Response.json({ items: [], next: null });
      }
    }
  });
  const user = userEvent.setup();
  navigate('/tags', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Tags', exact: true });
  expect(await screen.findByText('No tags found')).toBeTruthy();
  await user.click(button('Create tag'));
  const form = document.querySelector('form.directory-create');
  await user.type(within(form).getByLabelText('Tag name or namespace::name'), 'theme::Sea');
  await user.click(within(form).getByRole('button', { name: 'Create tag', exact: true }));

  expect(await screen.findByRole('heading', { name: 'Sea', exact: true })).toBeTruthy();
  expect(location.pathname).toBe('/tags/55');
  const post = requests.find((entry) => entry.pathname === '/api/tags' && entry.init.method === 'POST');
  expect(JSON.parse(post.init.body)).toEqual({ name: 'theme::Sea' });
  expect(post.init.headers['X-Gallery-Request']).toBe('1');
  expect((await screen.findByRole('alert')).textContent).toContain('Options unavailable');
  await waitFor(() => expect(requests.filter((entry) => entry.pathname === '/api/options').length).toBeGreaterThan(1));
});

test('shows the person description when profile counts are unavailable', async () => {
  mockApp({
    routes: {
      '/api/tags/11': () => Response.json({ id: 11, name: 'Ada', namespace: 'person', manual_order: false })
    }
  });
  navigate('/people/11', { replace: true });
  render(App);

  expect(await screen.findByRole('heading', { name: 'Ada', exact: true })).toBeTruthy();
  expect(screen.getByText('Albums and media linked to this person')).toBeTruthy();
});

test('opens the album assignments label editor and closes the dialog', async () => {
  const album = {
    id: 3,
    name: 'Trip',
    namespace: 'album',
    description: 'Notes',
    source_path: null,
    manual_order: false,
    media_count: 2,
    site_ids: []
  };
  const { requests } = mockApp({
    routes: {
      '/api/albums/3': () => Response.json(album),
      '/api/album/3/label': () => Response.json(emptyLabels)
    }
  });
  navigate('/albums/3', { replace: true });
  const user = userEvent.setup();
  render(App);

  await screen.findByRole('heading', { name: 'Trip', exact: true });
  await user.click(await screen.findByRole('button', { name: 'Assignments', exact: true }));
  const dialog = await screen.findByRole('dialog', { name: 'Trip' });
  expect(await within(dialog).findByRole('heading', { name: 'Tags' })).toBeTruthy();
  expect(requests.some((entry) => entry.pathname === '/api/album/3/label')).toBe(true);

  await fireEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
});
