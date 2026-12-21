import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import LabelEditor from '../src/LabelEditor.svelte';

const emptyLabels = { inferred_person: null, people: [], tags: [] };
const ada = { id: 21, name: 'Ada', namespace: 'person', description: null, source_path: null, manual_order: false };
const travel = { id: 12, name: 'Travel', namespace: 'theme', imported: false };
const trip = { id: 13, name: 'Trip', namespace: 'album', imported: false };

afterEach(() => vi.unstubAllGlobals());

function mockLabels(initial, update = labels => labels) {
  let current = initial;
  const requests = [];
  vi.stubGlobal('fetch', vi.fn(async (path, init) => {
    requests.push({ path, init });
    if (init?.method === 'POST') current = update(JSON.parse(init.body), current);
    return Response.json(current);
  }));
  return requests;
}

test('shows people and tags as one tag cloud with a single add button', async () => {
  const inferred = { id: 30, name: 'Inferred', namespace: 'person', description: null, source_path: null, manual_order: false };
  const imported = { id: 14, name: 'Imported', namespace: 'folder', imported: true };
  mockLabels({ inferred_person: inferred, people: [ada], tags: [travel, imported] });
  const { container } = render(LabelEditor, {
    props: { target: 'asset', id: 8, people: [ada], allTags: [travel, trip], onupdate: vi.fn() },
  });

  await screen.findByRole('heading', { name: 'Tags' });
  expect(screen.queryByRole('heading', { name: 'People' })).toBeNull();
  expect(screen.queryByRole('searchbox')).toBeNull();
  const cloud = container.querySelector('.chips');
  expect(cloud.querySelectorAll('.chip')).toHaveLength(5);
  expect(screen.getByRole('button', { name: 'Person Inferred' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Person Ada' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'theme::Travel' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'folder::Imported' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Remove Ada assignment' })).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Remove tag Travel' })).toBeTruthy();
  expect(screen.queryByRole('button', { name: 'Remove tag Imported' })).toBeNull();
  expect(screen.getAllByRole('button', { name: 'Add tag' })).toHaveLength(1);
  expect(screen.queryByRole('combobox')).toBeNull();
});

test('offers namespaces first, then tags in the chosen namespace', async () => {
  const requests = mockLabels(emptyLabels, body => body.tag_id === ada.id
    ? { ...emptyLabels, people: [ada] }
    : emptyLabels);
  render(LabelEditor, {
    props: { target: 'asset', id: 8, people: [ada], allTags: [travel, trip], onupdate: vi.fn() },
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  const initialOptions = (await screen.findAllByRole('option')).map(option => option.textContent.trim());
  expect(initialOptions).toEqual([
    'age::', 'album::', 'person::', 'releasedate::', 'site::', 'theme::',
  ]);

  await user.type(input, 'per');
  expect((await screen.findAllByRole('option')).map(option => option.textContent.trim()))
    .toContain('person::');
  await user.click(screen.getByRole('option', { name: 'person::' }));
  expect(input.value).toBe('person::');

  await screen.findByRole('option', { name: /Ada/ });
  await user.type(input, 'Ad');
  await user.click(screen.getByRole('option', { name: /Ada/ }));
  await waitFor(() => expect(requests.some(request => request.init?.method === 'POST')).toBe(true));
  const post = requests.find(request => request.init?.method === 'POST');
  expect(JSON.parse(post.init.body)).toEqual({ tag_id: ada.id });
  expect(await screen.findByRole('button', { name: 'Person Ada' })).toBeTruthy();
  expect(screen.queryByRole('combobox')).toBeNull();
});

test('adds a typed tag that does not exist yet', async () => {
  const grace = { id: 31, name: 'Grace', namespace: 'person', description: null, source_path: null, manual_order: false };
  const requests = mockLabels(emptyLabels, () => ({ ...emptyLabels, people: [grace] }));
  render(LabelEditor, {
    props: { target: 'asset', id: 8, people: [ada], allTags: [], onupdate: vi.fn() },
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  await user.type(input, 'person::Grace');
  await user.click(await screen.findByRole('option', { name: 'Create tag person::Grace' }));
  await waitFor(() => expect(requests.some(request => request.init?.method === 'POST')).toBe(true));
  const post = requests.find(request => request.init?.method === 'POST');
  expect(post.path).toBe('/api/asset/8/label');
  expect(JSON.parse(post.init.body)).toEqual({ tag: 'person::Grace' });
  expect(await screen.findByRole('button', { name: 'Person Grace' })).toBeTruthy();
});

test('creates a general tag when Enter submits a name without a namespace', async () => {
  const outdoor = { id: 40, name: 'Outdoor', namespace: '', imported: false };
  const requests = mockLabels(emptyLabels, () => ({ ...emptyLabels, tags: [outdoor] }));
  render(LabelEditor, {
    props: { target: 'asset', id: 8, people: [], allTags: [], onupdate: vi.fn() },
  });
  await screen.findByRole('heading', { name: 'Tags' });
  const user = userEvent.setup();

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const input = screen.getByRole('combobox', { name: 'Add tag' });
  await user.type(input, 'Outdoor');
  await user.keyboard('{Enter}');
  await waitFor(() => expect(requests.some(request => request.init?.method === 'POST')).toBe(true));
  const post = requests.find(request => request.init?.method === 'POST');
  expect(JSON.parse(post.init.body)).toEqual({ tag: 'Outdoor' });
  expect(await screen.findByRole('button', { name: 'Outdoor' })).toBeTruthy();
});

test('navigates suggestions with the keyboard and closes the input with Escape', async () => {
  const requests = mockLabels(emptyLabels, body => body.tag_id === travel.id
    ? { ...emptyLabels, tags: [travel] }
    : emptyLabels);
  render(LabelEditor, {
    props: { target: 'asset', id: 8, people: [], allTags: [travel], onupdate: vi.fn() },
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
  await waitFor(() => expect(requests.some(request => request.init?.method === 'POST')).toBe(true));
  expect(JSON.parse(requests.find(request => request.init?.method === 'POST').init.body))
    .toEqual({ tag_id: travel.id });

  await user.click(screen.getByRole('button', { name: 'Add tag' }));
  const reopened = screen.getByRole('combobox', { name: 'Add tag' });
  await fireEvent.keyDown(reopened, { key: 'Escape' });
  expect(screen.queryByRole('combobox', { name: 'Add tag' })).toBeNull();
});
