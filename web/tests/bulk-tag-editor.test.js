import { render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, test, vi } from 'vitest';
import BulkTagEditor from '../src/BulkTagEditor.svelte';
import { resetTagStore, tagStore } from '../src/tagStore.svelte.js';

const tag = { id: 4, name: 'Blue', namespace: 'color' };
const options = { people: [], albums: [], tags: [tag] };

// The editor sends requests through the shared api() module, so the tests
// record what it passes to fetch instead of injecting a request helper.
function setup(respond = () => Response.json({ changed: 2 })) {
  const requests = [];
  vi.stubGlobal(
    'fetch',
    vi.fn((path, init) => {
      requests.push({ path, init });
      return respond(path, requests.length);
    })
  );
  const onapplied = vi.fn();
  const onclose = vi.fn();
  resetTagStore();
  tagStore.options = options;
  const view = render(BulkTagEditor, { ids: [7, 8], onapplied, onclose });
  return { ...view, requests, onapplied, onclose, user: userEvent.setup() };
}

afterEach(() => {
  vi.unstubAllGlobals();
  resetTagStore();
});

const button = (name) => screen.getByRole('button', { name, exact: true });

test('adds an existing tag and a trimmed new tag in one request', async () => {
  const { user, requests, onapplied, onclose } = setup();
  expect(button('Add tags').disabled).toBe(true);
  await user.click(screen.getByRole('checkbox', { name: 'color::Blue' }));
  await user.type(screen.getByRole('textbox', { name: 'Create a tag' }), '  theme::Sea  ');
  expect(button('Remove tags').disabled).toBe(true);
  await user.click(button('Add tags'));
  expect(requests).toHaveLength(1);
  expect(requests[0].path).toBe('/api/media/labels');
  expect(requests[0].init.method).toBe('POST');
  expect(requests[0].init.headers['X-Gallery-Request']).toBe('1');
  expect(JSON.parse(requests[0].init.body)).toEqual({
    media_ids: [7, 8],
    tag_ids: [4],
    new_tag: 'theme::Sea',
    remove: false
  });
  expect(onapplied).toHaveBeenCalledWith(2);
  expect(onclose).toHaveBeenCalledOnce();
});

test('keeps selection on failure and lets the user retry removal', async () => {
  const { user, requests, onapplied, onclose } = setup((path, count) =>
    count === 1 ? Response.json({ error: 'Database unavailable' }, { status: 500 }) : Response.json({ changed: 1 })
  );
  const choice = screen.getByRole('checkbox', { name: 'color::Blue' });
  await user.click(choice);
  await user.click(button('Remove tags'));
  expect((await screen.findByRole('alert')).textContent).toBe('Database unavailable');
  expect(choice.checked).toBe(true);
  expect(onclose).not.toHaveBeenCalled();
  await user.click(button('Remove tags'));
  expect(requests[1].init.body).toBe(
    JSON.stringify({
      media_ids: [7, 8],
      tag_ids: [4],
      new_tag: null,
      remove: true
    })
  );
  expect(onapplied).toHaveBeenCalledWith(1);
});

test('search preserves picked tags and aborts the request when the editor closes', async () => {
  const remote = { id: 5, name: 'Ada', namespace: 'person' };
  const { user, requests, unmount } = setup(() => Response.json({ people: [remote], albums: [], tags: [] }));
  await user.click(screen.getByRole('checkbox', { name: 'color::Blue' }));
  await user.type(screen.getByRole('searchbox'), 'Ada &');
  await screen.findByRole('checkbox', { name: 'Person Ada' });
  expect(button('color::Blue')).toBeTruthy();
  expect(requests[0].path).toBe('/api/options?q=Ada%20%26');
  expect(requests[0].init.signal.aborted).toBe(false);
  unmount();
  expect(requests[0].init.signal.aborted).toBe(true);
});

test('prevents a second submit or dismiss while saving', async () => {
  let complete;
  const { user, requests, onapplied } = setup(
    () =>
      new Promise((resolve) => {
        complete = resolve;
      })
  );
  await user.click(screen.getByRole('checkbox', { name: 'color::Blue' }));
  await user.click(button('Add tags'));
  expect(button('Applying…').disabled).toBe(true);
  expect(button('Close').disabled).toBe(true);
  await user.click(button('Applying…'));
  expect(requests).toHaveLength(1);
  complete(Response.json({ changed: 1 }));
  await waitFor(() => expect(onapplied).toHaveBeenCalledWith(1));
});
