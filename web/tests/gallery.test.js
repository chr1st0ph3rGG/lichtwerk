import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import App from '../src/App.svelte';
import { session } from '../src/api.svelte.js';
import { resetTagStore } from '../src/tagStore.svelte.js';
import { navigate } from '../src/router.svelte.js';

const first = { id: 8, name: 'first.jpg', kind: 'image', version: 1 };
const middle = { id: 7, name: 'middle.jpg', kind: 'image', version: 1 };
const last = { id: 6, name: 'last.mp4', kind: 'video', version: 1 };
const trip = { id: 3, name: 'Trip', namespace: 'album', media_count: 2 };
const options = {
  people: [{ id: 11, namespace: 'person', name: 'Ada' }],
  tags: [{ id: 12, namespace: 'theme', name: 'Travel' }],
  albums: []
};

// The session and the route are module state, so every test starts signed out
// on the media page just like a fresh browser load.
beforeEach(() => {
  navigate('/media', { replace: true });
  resetTagStore();
  session.status = 'loading';
});

afterEach(() => vi.useRealTimers());

function mockGallery({
  signedIn = true,
  setupComplete = true,
  sourceOnline = true,
  authRequired = true,
  albums = [],
  responses = {}
} = {}) {
  const requests = [];
  const fetch = vi.fn(async (path, init) => {
    const { pathname, searchParams } = new URL(path, 'http://localhost');
    requests.push({ pathname, searchParams, init });
    if (typeof responses[pathname] === 'function') return responses[pathname]();
    if (responses[pathname]) return responses[pathname];
    switch (pathname) {
      case '/api/session':
        return signedIn
          ? Response.json({ authenticated: true, auth_required: authRequired })
          : Response.json({ code: 'sign_in_required' }, { status: 401 });
      case '/api/login':
        return JSON.parse(init.body).password === 'valid-password'
          ? Response.json({ authenticated: true })
          : Response.json({ code: 'invalid_password' }, { status: 401 });
      case '/api/options':
        return Response.json(options);
      case '/api/status':
        return Response.json({ state: 'done', setup_complete: setupComplete, source_online: sourceOnline });
      case '/api/setup':
        setupComplete = true;
        return Response.json({ setup_complete: true });
      case '/api/media':
        if (searchParams.has('cursor')) return Response.json({ items: [last], next: null });
        if (searchParams.get('kind') === 'video') return Response.json({ items: [last], next: null });
        return Response.json({ items: [first, middle], next: 'bTc' });
      case '/api/media/labels':
        return Response.json({ changed: 3 });
      case '/api/preview-settings':
        return Response.json({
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
            grid: { generated: 0, missing: 3, total: 3, queued: 0, failed: 0, percent: 0 },
            large: { generated: 0, missing: 2, total: 2, queued: 0, failed: 0, percent: 0 }
          }
        });
      case '/api/preview-progress':
        return Response.json({
          persistent_bytes: 0,
          large_bytes: 0,
          progress: {
            grid: { generated: 0, missing: 3, total: 3, queued: 0, failed: 0, percent: 0 },
            large: { generated: 0, missing: 2, total: 2, queued: 0, failed: 0, percent: 0 }
          }
        });
      case '/api/albums':
        return Response.json({ items: albums, next: null });
      case '/api/tags':
        return Response.json({ items: [], next: null });
      default:
        if (/^\/api\/albums\/\d+$/.test(pathname)) {
          if (responses[pathname]) return responses[pathname];
          const id = Number(pathname.split('/').at(-1));
          const found = [...albums, trip].find((album) => album.id === id);
          return Response.json({
            id,
            name: found?.name ?? `Album ${id}`,
            namespace: 'album',
            description: null,
            source_path: found?.source_path ?? null,
            manual_order: false,
            media_count: found?.media_count ?? 0,
            site_ids: []
          });
        }
        if (/^\/api\/albums\/\d+\/previews$/.test(pathname)) return Response.json({ queued: 0 });
        if (/^\/api\/albums\/\d+\/tags$/.test(pathname)) return Response.json([]);
        throw Error(`Unexpected request ${path}`);
    }
  });
  vi.stubGlobal('fetch', fetch);
  return requests;
}

const button = (name) => screen.getByRole('button', { name, exact: true });

test('opens the media source page from the sidebar source button instead of an import menu item', async () => {
  mockGallery({ responses: { '/api/failures': () => Response.json([]) } });
  const user = userEvent.setup();
  render(App);
  const library = await screen.findByRole('navigation', { name: 'Library' });
  expect(within(library).queryByRole('button', { name: 'Import', exact: true })).toBeNull();
  await user.click(screen.getByRole('button', { name: /Media source/ }));
  await screen.findByRole('heading', { name: 'Import', exact: true });
  expect(screen.getByText('Media source, catalog, and previews')).toBeTruthy();
});

test('requires a separate confirmation step and the exact word before rebuilding', async () => {
  const requests = mockGallery({
    responses: {
      '/api/failures': () => Response.json([]),
      '/api/scan/rebuild': () => Response.json({ id: 2 })
    }
  });
  navigate('/import', { replace: true });
  const user = userEvent.setup();
  render(App);
  const rebuild = await screen.findByRole('button', { name: 'Rebuild catalog' });
  const submissions = () => requests.filter((entry) => entry.pathname === '/api/scan/rebuild');

  await user.click(rebuild);
  let dialog = screen.getByRole('dialog', { name: 'Rebuild catalog' });
  expect(within(dialog).queryByRole('button', { name: 'Erase and rebuild catalog' })).toBeNull();
  await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
  expect(submissions()).toHaveLength(0);

  await user.click(rebuild);
  dialog = screen.getByRole('dialog', { name: 'Rebuild catalog' });
  await user.click(within(dialog).getByRole('button', { name: 'Continue to confirmation' }));
  const input = within(dialog).getByRole('textbox', { name: 'Type REBUILD to confirm' });
  const submit = within(dialog).getByRole('button', { name: 'Erase and rebuild catalog' });
  await user.type(input, 'rebuild');
  expect(submit.disabled).toBe(true);
  expect(submissions()).toHaveLength(0);
  await user.clear(input);
  await user.type(input, 'REBUILD');
  await user.click(submit);
  expect(submissions()).toHaveLength(1);
  expect(JSON.parse(submissions()[0].init.body)).toEqual({ confirmed: true, confirmation: 'REBUILD' });
});

test('extends selection across pages and submits the selected IDs to bulk tagging', async () => {
  const requests = mockGallery();
  const user = userEvent.setup();
  render(App);

  await user.click(await screen.findByRole('button', { name: 'Select media' }));
  await user.click(button('Select first.jpg'));
  await user.click(button('Load more'));
  await fireEvent.click(await screen.findByRole('button', { name: 'Select last.mp4' }), { shiftKey: true });
  expect(button('Select middle.jpg').getAttribute('aria-pressed')).toBe('true');
  await user.click(button('Tag selected media'));
  await user.click(screen.getByRole('checkbox', { name: 'theme::Travel' }));
  await user.click(button('Add tags'));

  await waitFor(() => {
    const request = requests.find((entry) => entry.pathname === '/api/media/labels');
    expect(JSON.parse(request.init.body)).toEqual({
      media_ids: [8, 7, 6],
      tag_ids: [12],
      new_tag: null,
      remove: false
    });
    expect(request.init.headers['X-Gallery-Request']).toBe('1');
  });
  await waitFor(() => expect(button('Tag selected media').disabled).toBe(true));
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('combines filters and clears the previous selection when results change', async () => {
  const requests = mockGallery();
  const user = userEvent.setup();
  render(App);

  await user.click(await screen.findByRole('button', { name: 'Select media' }));
  await user.click(button('Select first.jpg'));
  await user.click(button('Filters'));
  await user.selectOptions(screen.getByRole('combobox', { name: 'Person' }), '11');
  await user.click(button('Travel'));
  await user.click(button('Videos'));
  await user.type(screen.getByRole('searchbox', { name: 'Search media' }), 'last & clip');

  await waitFor(() => {
    const request = requests.filter((entry) => entry.pathname === '/api/media').at(-1);
    expect(Object.fromEntries(request.searchParams)).toEqual({
      person: '11',
      tags: '12',
      kind: 'video',
      q: 'last & clip'
    });
  });
  expect(Object.fromEntries(new URLSearchParams(location.search))).toEqual({
    person: '11',
    tags: '12',
    kind: 'video',
    q: 'last & clip'
  });
  const result = await screen.findByRole('button', { name: 'Select last.mp4' });
  expect(result.getAttribute('aria-pressed')).toBe('false');
  expect(button('Tag selected media').disabled).toBe(true);
});

test('select-all ignores text inputs and Escape exits selection mode', async () => {
  mockGallery();
  const user = userEvent.setup();
  render(App);

  await user.click(await screen.findByRole('button', { name: 'Select media' }));
  await fireEvent.keyDown(screen.getByRole('searchbox', { name: 'Search media' }), { key: 'a', ctrlKey: true });
  expect(button('Select first.jpg').getAttribute('aria-pressed')).toBe('false');
  await fireEvent.keyDown(button('Select first.jpg'), { key: 'a', ctrlKey: true });
  expect(button('Select first.jpg').getAttribute('aria-pressed')).toBe('true');
  expect(button('Select middle.jpg').getAttribute('aria-pressed')).toBe('true');
  await fireEvent.keyDown(button('Select first.jpg'), { key: 'Escape' });
  expect(button('Open first.jpg')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Tag selected media' })).toBeNull();
});

test('shows a rejected login and enters the gallery after a successful retry', async () => {
  mockGallery({ signedIn: false });
  const user = userEvent.setup();
  render(App);

  const password = await screen.findByLabelText('Password');
  await user.type(password, 'wrong');
  await user.click(button('Sign in'));
  await screen.findByText('Incorrect password');
  await user.clear(password);
  await user.type(password, 'valid-password');
  await user.click(button('Sign in'));
  expect(await screen.findByRole('heading', { name: 'All media' })).toBeTruthy();
});

test('waits for confirmation before starting the first scan', async () => {
  const requests = mockGallery({ setupComplete: false });
  const user = userEvent.setup();
  render(App);

  await screen.findByRole('heading', { name: 'Initial setup' });
  expect(requests.some((entry) => ['/api/setup', '/api/scan', '/api/media'].includes(entry.pathname))).toBe(false);
  await user.click(await screen.findByRole('button', { name: 'Start first scan' }));
  await screen.findByRole('heading', { name: 'All media' });
  const starts = requests.filter((entry) => entry.pathname === '/api/setup');
  expect(starts).toHaveLength(1);
  expect(starts[0].init.method).toBe('POST');
  expect(requests.some((entry) => entry.pathname === '/api/scan')).toBe(false);
});

test('disables confirmation when the media source is unavailable', async () => {
  const requests = mockGallery({ setupComplete: false, sourceOnline: false });
  const user = userEvent.setup();
  render(App);

  const start = await screen.findByRole('button', { name: 'Start first scan' });
  expect(start.disabled).toBe(true);
  await user.click(start);
  expect(requests.some((entry) => entry.pathname === '/api/setup')).toBe(false);
});

test('opens the library directly when password protection is off', async () => {
  const requests = mockGallery({ authRequired: false });
  render(App);

  await screen.findByRole('heading', { name: 'All media' });
  expect(screen.queryByLabelText('Password')).toBeNull();
  expect(screen.queryByRole('button', { name: 'Sign out' })).toBeNull();
  expect(requests.some((entry) => entry.pathname === '/api/login')).toBe(false);
});

test('opens the settings dialog from the header on any page', async () => {
  mockGallery();
  const user = userEvent.setup();
  render(App);

  await screen.findByRole('heading', { name: 'All media' });
  await user.click(button('Open settings'));

  expect(screen.getByRole('dialog', { name: 'Settings' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Light' }).getAttribute('aria-pressed')).toBe('true');

  await user.click(screen.getByRole('button', { name: 'Dark' }));
  expect(document.documentElement.dataset.theme).toBe('dark');
  await user.click(screen.getByRole('button', { name: 'Close' }));

  await waitFor(() => expect(screen.queryByRole('dialog')).toBeNull());
  await user.click(button('Photos'));
  await user.click(button('Open settings'));

  expect(screen.getByRole('dialog', { name: 'Settings' })).toBeTruthy();
});

test('renders the brand mark inline instead of a static image file', async () => {
  mockGallery();
  render(App);

  await screen.findByRole('heading', { name: 'All media' });
  const brand = screen.getByRole('button', { name: 'lichtwerk' });
  expect(brand.querySelector('svg.brand-mark')).toBeTruthy();
  expect(brand.querySelector('svg.brand-mark rect')).toBeTruthy();
  expect(brand.querySelector('img')).toBeNull();
});

test('restores gallery filters from the URL', async () => {
  const requests = mockGallery();
  navigate('/media?kind=video&q=last', { replace: true });
  render(App);

  await screen.findByRole('button', { name: 'Open last.mp4' });
  const request = requests.find((entry) => entry.pathname === '/api/media');
  expect(Object.fromEntries(request.searchParams)).toEqual({ kind: 'video', q: 'last' });
  expect(screen.getByRole('searchbox', { name: 'Search media' }).value).toBe('last');
});

test('opens an album from a shared link after resolving it', async () => {
  const requests = mockGallery({
    responses: {
      '/api/albums/3': Response.json({
        id: 3,
        name: 'Trip',
        namespace: 'album',
        description: 'Notes',
        manual_order: false,
        media_count: 2,
        site_ids: [],
        sites: []
      })
    }
  });
  navigate('/albums/3', { replace: true });
  render(App);

  expect(await screen.findByRole('heading', { name: 'Trip' })).toBeTruthy();
  expect(screen.getByText('Notes')).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'All albums' })).toBeNull();
  expect(requests.filter((entry) => entry.pathname === '/api/albums/3')).toHaveLength(1);
  expect(requests.some((entry) => entry.pathname === '/api/tags/3')).toBe(false);
  await waitFor(() => {
    const media = requests.filter((entry) => entry.pathname === '/api/media');
    expect(media).toHaveLength(1);
    expect(Object.fromEntries(media[0].searchParams)).toEqual({ gallery: '3' });
  });
  expect(requests.some((entry) => entry.pathname === '/api/albums')).toBe(false);
  await waitFor(() => {
    const warm = requests.filter((entry) => entry.pathname === '/api/albums/3/previews');
    expect(warm).toHaveLength(1);
    expect(warm[0].init).toEqual(
      expect.objectContaining({
        method: 'POST',
        body: '{}',
        headers: { 'Content-Type': 'application/json', 'X-Gallery-Request': '1' }
      })
    );
  });
});

test('records views in the history so the back button returns to the previous view', async () => {
  mockGallery({ albums: [trip] });
  const user = userEvent.setup();
  render(App);

  await screen.findByRole('heading', { name: 'All media' });
  await user.click(button('Albums'));
  await screen.findByRole('heading', { name: 'Albums' });
  expect(location.pathname).toBe('/albums');
  await user.click(button('Open Trip'));
  await screen.findByRole('heading', { name: 'Trip' });
  expect(location.pathname).toBe('/albums/3');

  history.back();
  await screen.findByRole('heading', { name: 'Albums' });
  expect(location.pathname).toBe('/albums');
});

test('shows grouped album tags below the photo count and opens a tag page', async () => {
  const travel = {
    id: 12,
    name: 'Travel',
    namespace: 'theme',
    description: null,
    source_path: null,
    manual_order: false
  };
  const ada = { id: 11, name: 'Ada', namespace: 'person', description: null, source_path: null, manual_order: false };
  const requests = mockGallery({
    responses: {
      '/api/tags/3': Response.json({ id: 3, name: 'Trip', namespace: 'album', media_count: 2, manual_order: false }),
      '/api/tags/12': Response.json(travel),
      '/api/albums/3/tags': Response.json([
        { namespace: 'person', tags: [ada] },
        { namespace: 'theme', tags: [travel] }
      ])
    }
  });
  const user = userEvent.setup();
  navigate('/albums/3', { replace: true });
  render(App);

  const heading = await screen.findByRole('heading', { name: 'Trip' });
  const count = await within(heading.parentElement).findByRole('img', { name: '2 photos' });
  const tags = await waitFor(() => {
    const summary = heading.parentElement.querySelector('.album-tags');
    expect(summary).toBeTruthy();
    return summary;
  });
  expect(count.compareDocumentPosition(tags) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  expect(requests.some((entry) => entry.pathname === '/api/albums/3/tags')).toBe(true);
  expect(within(tags).queryByText('People')).toBeNull();
  expect(within(tags).getByText('theme')).toBeTruthy();
  expect(within(tags).getByRole('button', { name: 'Person Ada' })).toBeTruthy();
  expect(within(tags).getByRole('button', { name: 'Travel' }).querySelector('svg.lucide-tag')).toBeTruthy();

  await user.click(within(tags).getByRole('button', { name: 'Travel', exact: true }));
  await screen.findByRole('heading', { name: 'Travel' });
  expect(location.pathname).toBe('/tags/12');
});

test('links tags in the single media view to their tag page', async () => {
  const travel = {
    id: 12,
    name: 'Travel',
    namespace: 'theme',
    description: null,
    source_path: null,
    manual_order: false
  };
  mockGallery({
    responses: {
      '/api/asset/8/label': Response.json({
        inferred_person: null,
        people: [],
        tags: [{ id: 12, name: 'Travel', namespace: 'theme', imported: false }]
      }),
      '/api/tags/12': Response.json(travel)
    }
  });
  const user = userEvent.setup();
  render(App);

  await screen.findByRole('heading', { name: 'All media' });
  await user.click(await screen.findByRole('button', { name: 'Open first.jpg' }));
  const dialog = await screen.findByRole('dialog');
  // jsdom reports a zero-sized dialog rect, so pointer events would count as outside.
  await fireEvent.click(await within(dialog).findByRole('button', { name: 'theme::Travel' }));

  await screen.findByRole('heading', { name: 'Travel' });
  expect(location.pathname).toBe('/tags/12');
  expect(screen.queryByRole('dialog')).toBeNull();
});

test('reports a shared link to a missing entry without loading the library', async () => {
  const requests = mockGallery({
    responses: {
      '/api/tags/99': Response.json({ code: 'not_found' }, { status: 404 })
    }
  });
  const user = userEvent.setup();
  navigate('/tags/99', { replace: true });
  render(App);

  const heading = await screen.findByRole('heading', { name: 'Entry not found' });
  expect(requests.some((entry) => entry.pathname === '/api/media')).toBe(false);
  await user.click(within(heading.closest('section')).getByRole('button', { name: 'Tags' }));
  await screen.findByRole('heading', { name: 'Tags' });
  expect(screen.queryByRole('heading', { name: 'Entry not found' })).toBeNull();
});

test('backs off idle status polling up to 30 seconds and stops on unmount', async () => {
  vi.useFakeTimers();
  const requests = mockGallery();
  const count = () => requests.filter((entry) => entry.pathname === '/api/status').length;
  const app = render(App);
  await vi.advanceTimersByTimeAsync(0);
  expect(count()).toBe(1);

  for (const delay of [3500, 7000, 14000, 28000, 30000, 30000]) {
    const before = count();
    await vi.advanceTimersByTimeAsync(delay - 1);
    expect(count()).toBe(before);
    await vi.advanceTimersByTimeAsync(1);
    expect(count()).toBe(before + 1);
  }

  app.unmount();
  const before = count();
  await vi.advanceTimersByTimeAsync(60000);
  expect(count()).toBe(before);
});

test('waits for a slow status request and aborts it on unmount', async () => {
  vi.useFakeTimers();
  let respond;
  const requests = mockGallery({
    responses: {
      '/api/status': () => new Promise((resolve) => (respond = resolve))
    }
  });
  const app = render(App);
  await vi.advanceTimersByTimeAsync(30000);
  const status = requests.filter((entry) => entry.pathname === '/api/status');
  expect(status).toHaveLength(1);
  expect(status[0].init.signal.aborted).toBe(false);

  app.unmount();
  expect(status[0].init.signal.aborted).toBe(true);
  respond(Response.json({ state: 'done', setup_complete: true }));
  await vi.advanceTimersByTimeAsync(30000);
  expect(requests.filter((entry) => entry.pathname === '/api/status')).toHaveLength(1);
});

test('refreshes immediately on import and scan start, then checks active scans every 3.5 seconds', async () => {
  vi.useFakeTimers();
  let state = 'done';
  const requests = mockGallery({
    responses: {
      '/api/status': () => Response.json({ id: 2, state, setup_complete: true, source_online: true }),
      '/api/failures': () => Response.json([]),
      '/api/scan': () => {
        state = 'queued';
        return Response.json({ id: 2 });
      }
    }
  });
  const count = (path) => requests.filter((entry) => entry.pathname === '/api/' + path).length;
  render(App);
  await vi.advanceTimersByTimeAsync(24500);
  expect(count('status')).toBe(4);
  expect(count('failures')).toBe(0);

  navigate('/import');
  await vi.advanceTimersByTimeAsync(0);
  expect(count('status')).toBe(5);
  expect(count('failures')).toBe(1);

  const start = button('Start scan');
  await fireEvent.click(start);
  await vi.advanceTimersByTimeAsync(0);
  expect(count('scan')).toBe(1);
  expect(count('status')).toBe(6);
  expect(start.disabled).toBe(true);

  state = 'running';
  await vi.advanceTimersByTimeAsync(3500);
  expect(count('status')).toBe(7);
  state = 'done';
  await vi.advanceTimersByTimeAsync(3500);
  expect(count('status')).toBe(8);
  expect(start.disabled).toBe(false);
});

test('renders preview failures that share a filename and variant', async () => {
  mockGallery({
    responses: {
      '/api/failures': () =>
        Response.json([
          ['same.jpg', 'grid', 'First failure'],
          ['same.jpg', 'grid', 'Second failure']
        ])
    }
  });
  navigate('/import', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Preview failures' });
  expect(await screen.findAllByText('same.jpg')).toHaveLength(2);
  expect(screen.getByText('First failure')).toBeTruthy();
  expect(screen.getByText('Second failure')).toBeTruthy();
});

test('reloads the gallery when a scan starts and finishes between status checks', async () => {
  vi.useFakeTimers();
  let id = 1;
  const requests = mockGallery({
    responses: {
      '/api/status': () => Response.json({ id, state: 'done', setup_complete: true, source_online: true })
    }
  });
  const count = (path) => requests.filter((entry) => entry.pathname === '/api/' + path).length;
  render(App);
  await vi.advanceTimersByTimeAsync(100);
  expect(count('media')).toBe(1);

  id = 2;
  await vi.advanceTimersByTimeAsync(3500);
  expect(count('media')).toBe(2);
  expect(count('options')).toBe(2);
});
