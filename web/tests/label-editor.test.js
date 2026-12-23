import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, expect, test, vi } from 'vitest';
import LabelEditor from '../src/LabelEditor.svelte';
import { resetTagStore, tagStore } from '../src/tagStore.svelte.js';

const emptyLabels = { inferred_person: null, people: [], tags: [] };
const ada = { id: 21, name: 'Ada', namespace: 'person', description: null, source_path: null, manual_order: false };
const travel = { id: 12, name: 'Travel', namespace: 'theme', imported: false };
const trip = { id: 13, name: 'Trip', namespace: 'album', imported: false };

beforeEach(() => resetTagStore());

afterEach(() => vi.unstubAllGlobals());

function setOptions(people = [], allTags = []) {
  tagStore.options = {
    people,
    tags: allTags.filter((tag) => tag.namespace !== 'album'),
    albums: allTags.filter((tag) => tag.namespace === 'album')
  };
}

function mockLabels(initial, { update = (labels) => labels, tags = () => ({ items: [], next: null }) } = {}) {
  let current = initial;
  const requests = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path, init) => {
      requests.push({ path, init });
      const url = new URL(path, 'http://localhost');
      if (url.pathname === '/api/options') {
        return Response.json({ people: [], tags: [], albums: [] });
      }
      if (url.pathname === '/api/tags') {
        return Response.json(await tags(url.searchParams));
      }
      if (init?.method === 'POST') current = update(JSON.parse(init.body), current);
      return Response.json(current);
    })
  );
  return requests;
}

function fromTags(list) {
  return (params) => {
    const namespace = params.get('namespace') ?? '';
    const needle = (params.get('q') ?? '').toLowerCase();
    return {
      items: list.filter((tag) => tag.namespace === namespace && tag.name.toLowerCase().includes(needle)),
      next: null
    };
  };
}

test('shows people and tags in one cloud and lets an imported album be removed from a photo', async () => {
  const inferred = {
    id: 30,
    name: 'Inferred',
    namespace: 'person',
    description: null,
    source_path: null,
    manual_order: false
  };
  const imported = { id: 14, name: 'Vacation', namespace: 'album', imported: true };
  const requests = mockLabels(
    { inferred_person: inferred, people: [ada], tags: [travel, imported] },
    {
      update: (_, labels) => ({ ...labels, tags: [travel] })
    }
  );
  setOptions([ada], [travel, trip]);
  const { container } = render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });

  await screen.findByRole('heading', { name: 'Tags' });
  expect(screen.queryByRole('heading', { name: 'People' })).toBeNull();
  expect(screen.queryByRole('searchbox')).toBeNull();
  const cloud = container.querySelector('.chips');
  expect(cloud.querySelectorAll('.chip')).toHaveLength(5);
  expect(screen.getByRole('button', { name: 'Person Inferred' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Person Ada' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'theme::Travel' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Album Vacation' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Remove Ada assignment' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Remove tag Travel' })).toBeTruthy();
  await fireEvent.click(screen.getByRole('button', { name: 'Remove tag Vacation' }));
  await waitFor(() => expect(screen.queryByRole('button', { name: 'Album Vacation' })).toBeNull());
  const post = requests.find((request) => request.init?.method === 'POST');
  expect(JSON.parse(post.init.body)).toEqual({ tag_id: imported.id, remove: true });
  expect(screen.getAllByRole('button', { name: 'Add tag' })).toHaveLength(1);
  expect(screen.queryByRole('combobox')).toBeNull();
});

test('offers namespaces first, then tags in the chosen namespace', async () => {
  const requests = mockLabels(emptyLabels, {
    update: (body) => (body.tag_id === ada.id ? { ...emptyLabels, people: [ada] } : emptyLabels),
    tags: fromTags([ada])
  });
  setOptions([ada], [travel, trip]);
  render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  const initialOptions = (await screen.findAllByRole('option')).map((option) => option.textContent.trim());
  expect(initialOptions).toEqual(['age::', 'album::', 'person::', 'releasedate::', 'site::', 'theme::']);

  await user.type(input, 'per');
  expect((await screen.findAllByRole('option')).map((option) => option.textContent.trim())).toContain('person::');
  await user.click(screen.getByRole('option', { name: 'person::' }));
  expect(input.value).toBe('person::');

  await screen.findByRole('option', { name: /Ada/ });
  await user.type(input, 'Ad');
  await user.click(screen.getByRole('option', { name: /Ada/ }));
  await waitFor(() => expect(requests.some((request) => request.init?.method === 'POST')).toBe(true));
  const post = requests.find((request) => request.init?.method === 'POST');
  expect(JSON.parse(post.init.body)).toEqual({ tag_id: ada.id });
  expect(await screen.findByRole('button', { name: 'Person Ada' })).toBeTruthy();
  expect(screen.queryByRole('combobox')).toBeNull();
});

test('adds a typed tag that does not exist yet', async () => {
  const grace = {
    id: 31,
    name: 'Grace',
    namespace: 'person',
    description: null,
    source_path: null,
    manual_order: false
  };
  const requests = mockLabels(emptyLabels, {
    update: () => ({ ...emptyLabels, people: [grace] }),
    tags: fromTags([ada])
  });
  render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  await user.type(input, 'person::Grace');
  await user.click(await screen.findByRole('option', { name: 'Create tag person::Grace' }));
  await waitFor(() => expect(requests.some((request) => request.init?.method === 'POST')).toBe(true));
  const post = requests.find((request) => request.init?.method === 'POST');
  expect(post.path).toBe('/api/asset/8/label');
  expect(JSON.parse(post.init.body)).toEqual({ tag: 'person::Grace' });
  expect(await screen.findByRole('button', { name: 'Person Grace' })).toBeTruthy();
});

test('creates a general tag when Enter submits a name without a namespace', async () => {
  const outdoor = { id: 40, name: 'Outdoor', namespace: '', imported: false };
  const requests = mockLabels(emptyLabels, {
    update: () => ({ ...emptyLabels, tags: [outdoor] }),
    tags: fromTags([outdoor])
  });
  render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  await user.type(input, 'Outdoor');
  await user.keyboard('{Enter}');
  await waitFor(() => expect(requests.some((request) => request.init?.method === 'POST')).toBe(true));
  const post = requests.find((request) => request.init?.method === 'POST');
  expect(JSON.parse(post.init.body)).toEqual({ tag: 'Outdoor' });
  expect(await screen.findByRole('button', { name: 'Outdoor' })).toBeTruthy();
});

test('navigates suggestions with the keyboard and closes the input with Escape', async () => {
  const requests = mockLabels(emptyLabels, {
    update: (body) => (body.tag_id === travel.id ? { ...emptyLabels, tags: [travel] } : emptyLabels),
    tags: fromTags([travel])
  });
  render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  await user.type(input, 'theme::');
  const option = await screen.findByRole('option', { name: 'theme::Travel' });
  await fireEvent.keyDown(input, { key: 'ArrowDown' });
  expect(option.getAttribute('aria-selected')).toBe('true');
  await fireEvent.keyDown(input, { key: 'Enter' });
  await waitFor(() => expect(requests.some((request) => request.init?.method === 'POST')).toBe(true));
  expect(JSON.parse(requests.find((request) => request.init?.method === 'POST').init.body)).toEqual({
    tag_id: travel.id
  });

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const reopened = screen.getByRole('combobox', { name: 'Add tag' });
  await fireEvent.keyDown(reopened, { key: 'Escape' });
  expect(screen.queryByRole('combobox', { name: 'Add tag' })).toBeNull();
});

test('hides suggestions while the tag input is not focused', async () => {
  mockLabels(emptyLabels, { tags: fromTags([ada]) });
  render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  await user.type(input, 'per');
  await screen.findByRole('option', { name: 'person::' });

  await fireEvent.blur(input);
  expect(screen.queryByRole('option')).toBeNull();
  expect(input).toBeTruthy();

  await fireEvent.focus(input);
  expect(await screen.findByRole('option', { name: 'person::' })).toBeTruthy();
});

test('loads more suggestions when scrolling to the bottom', async () => {
  const bea = { id: 22, name: 'Bea', namespace: 'person', description: null, source_path: null, manual_order: false };
  const cleo = { id: 23, name: 'Cleo', namespace: 'person', description: null, source_path: null, manual_order: false };
  const pageRequests = [];
  mockLabels(emptyLabels, {
    tags: (params) => {
      pageRequests.push(params);
      if (params.get('cursor') === 'cursor-2') return { items: [cleo], next: null };
      return { items: [ada, bea], next: 'cursor-2' };
    }
  });
  render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  await user.click(screen.getByRole('option', { name: 'person::' }));
  await screen.findByRole('option', { name: /Bea/ });
  expect(pageRequests[0].get('namespace')).toBe('person');
  expect(pageRequests[0].get('limit')).toBe('30');
  expect(pageRequests[0].get('cursor')).toBeNull();

  const list = screen.getByRole('listbox', { name: 'Tag suggestions' });
  Object.defineProperty(list, 'scrollHeight', { value: 300, configurable: true });
  Object.defineProperty(list, 'clientHeight', { value: 120, configurable: true });
  Object.defineProperty(list, 'scrollTop', { value: 180, configurable: true });
  await fireEvent.scroll(list);

  await waitFor(() => expect(pageRequests).toHaveLength(2));
  expect(pageRequests[1].get('cursor')).toBe('cursor-2');
  expect(await screen.findByRole('option', { name: /Cleo/ })).toBeTruthy();
});

test('searches all matching tags on the server as the user types', async () => {
  const zoe = { id: 99, name: 'Zoe', namespace: 'person', description: null, source_path: null, manual_order: false };
  const queries = [];
  mockLabels(emptyLabels, {
    tags: (params) => {
      queries.push({ namespace: params.get('namespace'), q: params.get('q') });
      return { items: params.get('q') === 'Zo' ? [zoe] : [], next: null };
    }
  });
  render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  await user.click(screen.getByRole('option', { name: 'person::' }));
  await user.type(input, 'Zo');

  await screen.findByRole('option', { name: /Zoe/ });
  expect(queries).toContainEqual({ namespace: 'person', q: 'Zo' });
});
