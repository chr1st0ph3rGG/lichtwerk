import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, expect, test, vi } from 'vitest';
import FilterPanel from '../src/FilterPanel.svelte';
import { session } from '../src/api.svelte.js';
import { navigate, route } from '../src/router.svelte.js';
import { remember, resetTagStore, tagStore } from '../src/tagStore.svelte.js';

const ada = { id: 11, name: 'Ada', namespace: 'person' };
const travel = { id: 12, name: 'Travel', namespace: 'theme' };
const trail = { id: 13, name: 'Trail', namespace: 'theme' };

beforeEach(() => {
  navigate('/media', { replace: true });
  resetTagStore();
  session.status = 'active';
  tagStore.options = { people: [ada], tags: [travel], albums: [] };
  remember(ada, travel);
});

test('debounces option search and sends filter changes through the route', async () => {
  const requests = [];
  vi.stubGlobal(
    'fetch',
    vi.fn(async (path) => {
      requests.push(path);
      return Response.json({ people: [], tags: [trail], albums: [] });
    })
  );
  const setError = vi.fn();
  const user = userEvent.setup();
  render(FilterPanel, { props: { open: true, setError } });

  await user.selectOptions(screen.getByRole('combobox', { name: 'Person' }), '11');
  expect(route.personFilter).toBe(11);
  expect(location.search).toBe('?person=11');
  await fireEvent.click(document.querySelector('.selected-filters .chip'));
  expect(route.personFilter).toBe(null);

  const search = screen.getByRole('searchbox');
  await user.type(search, 'tra');
  expect(requests).toEqual([]);
  await waitFor(() => expect(requests).toEqual(['/api/options?q=tra']));
  const panel = document.querySelector('.filter-panel');
  expect(within(panel).getByRole('button', { name: 'Trail' })).toBeTruthy();
  expect(within(panel).queryByRole('button', { name: 'Travel' })).toBeNull();

  await user.click(within(panel).getByRole('button', { name: 'Trail' }));
  expect(route.tags).toEqual([13]);
  expect(location.search).toBe('?tags=13');
  expect(document.querySelector('.selected-filters .chip').textContent).toContain('Trail');
  await fireEvent.click(document.querySelector('.selected-filters .chip'));
  expect(route.tags).toEqual([]);

  navigate('/albums');
  await waitFor(() => expect(search.value).toBe(''));
  expect(within(document.querySelector('.filter-panel')).getByRole('button', { name: 'Travel' })).toBeTruthy();
});
