import { render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { expect, test, vi } from 'vitest';
import BulkTagEditor from '../src/BulkTagEditor.svelte';

const tag = { id: 4, name: 'Blue', namespace: 'color' };
const options = { people: [], albums: [], tags: [tag] };

function setup(api = vi.fn().mockResolvedValue({ changed: 2 })) {
  const onapplied = vi.fn();
  const onclose = vi.fn();
  const view = render(BulkTagEditor, { ids: [7, 8], options, api, onapplied, onclose });
  return { ...view, api, onapplied, onclose, user: userEvent.setup() };
}

const button = name => screen.getByRole('button', { name, exact: true });

test('adds an existing tag and a trimmed new tag in one request', async () => {
  const { user, api, onapplied, onclose } = setup();
  expect(button('Add tags').disabled).toBe(true);
  await user.click(screen.getByRole('checkbox', { name: 'color::Blue' }));
  await user.type(screen.getByRole('textbox', { name: 'Create a tag' }), '  theme::Sea  ');
  expect(button('Remove tags').disabled).toBe(true);
  await user.click(button('Add tags'));
  expect(api).toHaveBeenCalledWith('/media/labels', {
    body: { media_ids: [7, 8], tag_ids: [4], new_tag: 'theme::Sea', remove: false },
  });
  expect(onapplied).toHaveBeenCalledWith(2);
  expect(onclose).toHaveBeenCalledOnce();
});

test('keeps selection on failure and lets the user retry removal', async () => {
  const api = vi.fn().mockRejectedValueOnce(Error('Database unavailable')).mockResolvedValueOnce({ changed: 1 });
  const { user, onapplied, onclose } = setup(api);
  const choice = screen.getByRole('checkbox', { name: 'color::Blue' });
  await user.click(choice);
  await user.click(button('Remove tags'));
  expect((await screen.findByRole('alert')).textContent).toBe('Database unavailable');
  expect(choice.checked).toBe(true);
  expect(onclose).not.toHaveBeenCalled();
  await user.click(button('Remove tags'));
  expect(api).toHaveBeenLastCalledWith('/media/labels', {
    body: { media_ids: [7, 8], tag_ids: [4], new_tag: null, remove: true },
  });
  expect(onapplied).toHaveBeenCalledWith(1);
});

test('search preserves picked tags and aborts the request when the editor closes', async () => {
  const remote = { id: 5, name: 'Ada', namespace: 'person' };
  const api = vi.fn().mockResolvedValue({ people: [remote], albums: [], tags: [] });
  const { user, unmount } = setup(api);
  await user.click(screen.getByRole('checkbox', { name: 'color::Blue' }));
  await user.type(screen.getByRole('searchbox'), 'Ada &');
  await screen.findByRole('checkbox', { name: 'person::Ada' });
  expect(button('color::Blue')).toBeTruthy();
  expect(api.mock.calls[0][0]).toBe('/options?q=Ada%20%26');
  const { signal } = api.mock.calls[0][1];
  expect(signal.aborted).toBe(false);
  unmount();
  expect(signal.aborted).toBe(true);
});

test('prevents a second submit or dismiss while saving', async () => {
  let complete;
  const api = vi.fn(() => new Promise(resolve => { complete = resolve; }));
  const { user, onapplied } = setup(api);
  await user.click(screen.getByRole('checkbox', { name: 'color::Blue' }));
  await user.click(button('Add tags'));
  expect(button('Applying…').disabled).toBe(true);
  expect(button('Close').disabled).toBe(true);
  await user.click(button('Applying…'));
  expect(api).toHaveBeenCalledOnce();
  complete({ changed: 1 });
  await waitFor(() => expect(onapplied).toHaveBeenCalledWith(1));
});
