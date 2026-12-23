import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import TagDirectory from '../src/TagDirectory.svelte';
import { resetProfileView } from '../src/profileView.svelte.js';
import { resetPeopleDirectory } from '../src/peopleDirectory.svelte.js';
import { resetTagStore } from '../src/tagStore.svelte.js';
import { navigate, route } from '../src/router.svelte.js';

const person = { id: 11, name: 'Ada', namespace: 'person', album_count: 1, video_count: 0, image_count: 2 };
const grace = { id: 12, name: 'Grace', namespace: 'person', album_count: 0, video_count: 1, image_count: 0 };
const trip = { id: 3, name: 'Trip', namespace: 'album', media_count: 2, source_path: '/media/Trip' };
const autumn = { id: 4, name: 'Autumn', namespace: 'album', media_count: 1 };
const travel = { id: 13, name: 'Travel', namespace: 'theme', description: 'Trips and beaches' };
const outdoor = { id: 14, name: 'Outdoor', namespace: '' };

beforeEach(() => {
  navigate('/media', { replace: true });
  resetPeopleDirectory();
  resetProfileView();
  resetTagStore();
});

afterEach(() => {
  vi.useRealTimers();
});

function directoryProps(overrides = {}) {
  return { revision: 0, scanRevision: 0, oncreate: vi.fn(), ...overrides };
}

test('loads entries, opens them, filters by scope, sorts, and loads more', async () => {
  const requests = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path) => {
      const url = new URL(path, 'http://localhost');
      const params = Object.fromEntries(url.searchParams);
      requests.push(params);
      if (params.cursor === 'more') return Response.json({ items: [autumn], next: null });
      if (params.scope === 'album') return Response.json({ items: [trip], next: 'more' });
      return Response.json({ items: [person, trip, travel, outdoor], next: 'more' });
    })
  );
  const props = directoryProps();
  render(TagDirectory, { props });

  expect(await screen.findByText('Ada')).toBeTruthy();
  expect(within(screen.getByText('Ada').closest('button')).getByRole('img', { name: '1 album' })).toBeTruthy();
  expect(within(screen.getByText('Ada').closest('button')).getByRole('img', { name: '2 photos' })).toBeTruthy();
  expect(within(screen.getByText('Trip').closest('button')).getByRole('img', { name: '2 photos' })).toBeTruthy();
  expect(screen.getByText('Trips and beaches')).toBeTruthy();
  expect(screen.getByText('theme')).toBeTruthy();
  expect(screen.getByText('Trip').getAttribute('title')).toBe('/media/Trip');
  expect(screen.getByText('Ada').getAttribute('title')).toBe('Ada');

  await fireEvent.click(screen.getByText('Ada').closest('button'));
  expect(location.pathname).toBe('/people/11');
  expect(route.page).toBe('people');

  await fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
  expect(await screen.findByText('Autumn')).toBeTruthy();
  expect(requests.at(-1).cursor).toBe('more');
  expect(screen.queryByRole('button', { name: 'Load more' })).toBeNull();

  await fireEvent.click(screen.getByRole('button', { name: 'Albums' }));
  await waitFor(() => expect(requests.some((request) => request.scope === 'album')).toBe(true));
  await waitFor(() => expect(screen.queryByText('Ada')).toBeNull());

  await fireEvent.change(screen.getByLabelText('Sort by'), { target: { value: 'name_asc' } });
  await waitFor(() => expect(requests.some((request) => request.sort === 'name_asc')).toBe(true));
});

test('debounces search input and shows the no-results state', async () => {
  const requests = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path) => {
      const url = new URL(path, 'http://localhost');
      const params = Object.fromEntries(url.searchParams);
      requests.push(params);
      if (params.q === 'missing') return Response.json({ items: [], next: null });
      return Response.json({ items: [travel], next: null });
    })
  );
  const user = userEvent.setup();
  render(TagDirectory, { props: directoryProps() });

  await screen.findByText('Travel');
  await user.type(screen.getByRole('searchbox', { name: 'Search tags, people, and albums' }), 'missing');
  await waitFor(() => expect(requests.some((request) => request.q === 'missing')).toBe(true));
  expect(requests.some((request) => request.q === 'm')).toBe(false);
  expect(await screen.findByText('No matching entries.')).toBeTruthy();
});

test('shows loading, error, and empty states', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(() => new Promise(() => {}))
  );
  const loading = render(TagDirectory, { props: directoryProps() });
  expect(screen.getByRole('status').textContent).toBe('Loading…');
  loading.unmount();

  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json({ error: 'Unavailable' }, { status: 503 }))
  );
  const failing = render(TagDirectory, { props: directoryProps() });
  expect((await screen.findByRole('alert')).textContent).toBe('Unavailable');
  expect(screen.queryByText('No tags found')).toBeNull();
  failing.unmount();

  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json({ items: [], next: null }))
  );
  render(TagDirectory, { props: directoryProps() });
  expect(await screen.findByText('No tags found')).toBeTruthy();
});

test('creates a tag, prevents duplicates while pending, and recovers from errors', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json({ items: [], next: null }))
  );
  let resolveCreate;
  const oncreate = vi.fn();
  const user = userEvent.setup();
  render(TagDirectory, { props: directoryProps({ oncreate }) });
  await screen.findByText('No tags found');

  await user.click(screen.getByRole('button', { name: 'Create tag' }));
  const form = document.querySelector('form.directory-create');
  const input = within(form).getByLabelText('Tag name or namespace::name');
  expect(document.activeElement).toBe(input);
  const submit = within(form).getByRole('button', { name: 'Create tag' });
  expect(submit.disabled).toBe(true);
  await user.type(input, '   ');
  expect(submit.disabled).toBe(true);
  await user.clear(input);
  await user.type(input, '  theme::Sea  ');
  expect(submit.disabled).toBe(false);

  oncreate.mockImplementationOnce(() => new Promise((resolve) => (resolveCreate = resolve)));
  await user.click(submit);
  expect(oncreate).toHaveBeenCalledWith('theme::Sea');
  expect(submit.disabled).toBe(true);
  expect(within(form).getByRole('button', { name: 'Cancel' }).disabled).toBe(true);
  resolveCreate();
  await waitFor(() => expect(submit.disabled).toBe(false));

  oncreate.mockRejectedValueOnce(new Error('Name taken'));
  await user.click(submit);
  expect((await screen.findByRole('alert')).textContent).toBe('Name taken');
  expect(submit.disabled).toBe(false);
  await user.click(within(form).getByRole('button', { name: 'Cancel' }));
  expect(document.querySelector('form.directory-create')).toBeNull();

  await user.click(screen.getByRole('button', { name: 'Create tag' }));
  expect(document.querySelector('form.directory-create')).toBeTruthy();
  expect(screen.queryByRole('alert')).toBeNull();
});

test('lists people with letter filters and forwards the filter to load more', async () => {
  const requests = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path) => {
      const url = new URL(path, 'http://localhost');
      const params = Object.fromEntries(url.searchParams);
      requests.push(params);
      if (params.cursor === 'more') return Response.json({ items: [grace], next: null });
      return Response.json({ items: [person], next: 'more' });
    })
  );
  const props = directoryProps({ peopleOnly: true });
  render(TagDirectory, { props });

  expect(await screen.findByText('Ada')).toBeTruthy();
  expect(screen.getByRole('searchbox', { name: 'Search people' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Create tag' })).toBeNull();
  expect(screen.getByRole('group', { name: 'Filter people by first letter' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Other first characters' })).toBeTruthy();
  await fireEvent.click(screen.getByText('Ada').closest('button'));
  expect(location.pathname).toBe('/people/11');
  expect(route.page).toBe('people');

  await fireEvent.click(screen.getByRole('button', { name: 'A', exact: true }));
  await waitFor(() => expect(requests.some((request) => request.initial === 'A')).toBe(true));
  await fireEvent.click(screen.getByRole('button', { name: 'Load more' }));
  await waitFor(() => expect(requests.some((request) => request.cursor === 'more')).toBe(true));
  const more = requests.find((request) => request.cursor === 'more');
  expect(more.scope).toBe('person');
  expect(more.initial).toBe('A');
  expect(await screen.findByText('Grace')).toBeTruthy();

  const before = requests.length;
  await fireEvent.click(screen.getByRole('button', { name: 'All', exact: true }));
  await waitFor(() => expect(requests.length).toBeGreaterThan(before));
  expect(requests.at(-1).scope).toBe('person');
  expect(requests.at(-1).initial).toBeUndefined();
});

test('shows the people empty states for all letters and filtered letters', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => Response.json({ items: [], next: null }))
  );
  render(TagDirectory, { props: directoryProps({ peopleOnly: true }) });

  expect(await screen.findByText('No people found.')).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'A', exact: true }));
  expect(await screen.findByText('No matching entries.')).toBeTruthy();
});

test('aborts superseded requests and ignores their stale responses', async () => {
  vi.useFakeTimers();
  const pending = [];
  const fetch = vi.fn(
    (path, init) =>
      new Promise((resolve) => {
        pending.push({
          signal: init.signal,
          params: Object.fromEntries(new URL(path, 'http://localhost').searchParams),
          resolve
        });
      })
  );
  vi.stubGlobal('fetch', fetch);
  const view = render(TagDirectory, { props: directoryProps() });
  await vi.advanceTimersByTimeAsync(0);
  expect(fetch).toHaveBeenCalledTimes(1);
  const first = pending[0];
  expect(first.signal.aborted).toBe(false);

  await fireEvent.input(screen.getByRole('searchbox', { name: 'Search tags, people, and albums' }), {
    target: { value: 'Ada' }
  });
  await vi.advanceTimersByTimeAsync(0);
  expect(first.signal.aborted).toBe(true);
  expect(fetch).toHaveBeenCalledTimes(1);
  await vi.advanceTimersByTimeAsync(220);
  expect(fetch).toHaveBeenCalledTimes(2);
  const second = pending[1];
  expect(second.params.q).toBe('Ada');

  first.resolve(Response.json({ items: [trip], next: null }));
  await vi.advanceTimersByTimeAsync(0);
  expect(screen.queryByText('Trip')).toBeNull();
  second.resolve(Response.json({ items: [person], next: null }));
  await vi.advanceTimersByTimeAsync(0);
  expect(screen.getByText('Ada')).toBeTruthy();

  view.unmount();
  expect(second.signal.aborted).toBe(true);
});
