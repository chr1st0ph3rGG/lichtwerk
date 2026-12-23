import { render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import App from '../src/App.svelte';
import { session } from '../src/api.svelte.js';
import { resetDirectories } from '../src/directoryState.svelte.js';
import { resetTagStore } from '../src/tagStore.svelte.js';
import { navigate } from '../src/router.svelte.js';

const guest = { id: 21, name: 'Guest person', namespace: 'person', album_count: 0, video_count: 0, image_count: 0 };
const person = { id: 11, name: 'Person B', namespace: 'person', album_count: 1, video_count: 0, image_count: 0 };

beforeEach(() => {
  navigate('/media', { replace: true });
  resetDirectories();
  resetTagStore();
  session.status = 'loading';
});

afterEach(() => {
  Object.defineProperty(window, 'scrollY', { value: 0, configurable: true });
});

function mockDirectory() {
  const requests = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path) => {
      const { pathname, searchParams } = new URL(path, 'http://localhost');
      requests.push({ pathname, searchParams });
      switch (pathname) {
        case '/api/session':
          return Response.json({ authenticated: true, auth_required: true });
        case '/api/options':
          return Response.json({ people: [guest, person], tags: [], albums: [] });
        case '/api/status':
          return Response.json({ state: 'done', setup_complete: true, source_online: true });
        case '/api/tags': {
          const initial = searchParams.get('initial');
          const items = initial === 'P' ? [person] : initial === 'G' ? [guest] : [person, guest];
          return Response.json({ items, next: null });
        }
        case '/api/tags/11':
          return Response.json({ ...person, manual_order: false });
        case '/api/albums':
          return Response.json({ items: [], next: null });
        case '/api/media':
          return Response.json({ items: [], next: null });
        default:
          throw Error(`Unexpected request ${path}`);
      }
    })
  );
  return requests;
}

test('restores the people letter filter, loaded pages, and scroll position after a browser back navigation', async () => {
  mockDirectory();
  const user = userEvent.setup();
  const scrollTo = vi.spyOn(window, 'scrollTo');
  render(App);

  const library = await screen.findByRole('navigation', { name: 'Library' });
  await user.click(within(library).getByRole('button', { name: 'People', exact: true }));
  await screen.findByRole('button', { name: /Person B/ });
  const letterP = screen.getByRole('button', { name: 'P', exact: true });
  await user.click(letterP);
  await waitFor(() => expect(screen.queryByRole('button', { name: /Guest person/ })).toBeNull());
  expect(letterP.getAttribute('aria-pressed')).toBe('true');

  Object.defineProperty(window, 'scrollY', { value: 420, configurable: true });
  await user.click(screen.getByRole('button', { name: /Person B/ }));
  await screen.findByRole('heading', { name: 'Person B', exact: true });

  scrollTo.mockClear();
  history.back();
  await screen.findByRole('heading', { name: 'People', exact: true });
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'P', exact: true }).getAttribute('aria-pressed')).toBe('true')
  );
  await waitFor(() => expect(scrollTo.mock.calls.some(([x, y]) => x === 0 && y === 420)).toBe(true));
  expect(screen.getByRole('button', { name: /Person B/ })).toBeTruthy();
  expect(screen.queryByRole('button', { name: /Guest person/ })).toBeNull();
});

test('lands at the top of All people when the profile was not opened from the directory', async () => {
  mockDirectory();
  const user = userEvent.setup();
  const scrollTo = vi.spyOn(window, 'scrollTo');
  navigate('/people/11', { replace: true });
  render(App);

  await screen.findByRole('heading', { name: 'Person B', exact: true });
  scrollTo.mockClear();
  const library = await screen.findByRole('navigation', { name: 'Library' });
  await user.click(within(library).getByRole('button', { name: 'People', exact: true }));
  await screen.findByRole('heading', { name: 'People', exact: true });

  expect(screen.getByRole('button', { name: 'All', exact: true }).getAttribute('aria-pressed')).toBe('true');
  expect(await screen.findByRole('button', { name: /Guest person/ })).toBeTruthy();
  await waitFor(() => expect(scrollTo).toHaveBeenCalledWith(0, 0));
  expect(scrollTo.mock.calls.every(([x, y]) => x === 0 && y === 0)).toBe(true);
});
