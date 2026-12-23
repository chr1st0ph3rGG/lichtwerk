import { render } from '@testing-library/svelte';
import { expect, test } from 'vitest';
import TagOptionList from '../src/TagOptionList.svelte';

const tags = [
  { id: 1, name: 'Travel', namespace: 'theme' },
  { id: 2, name: 'Trip', namespace: 'album', source_path: '/media/Trip' },
  { id: 3, name: 'Outdoor', namespace: '' },
  { id: 4, name: 'Ada', namespace: 'person' }
];

test('groups styled namespaces under labeled optgroups and keeps general tags first', () => {
  render(TagOptionList, { props: { tags } });

  const groups = [...document.querySelectorAll('optgroup')];
  expect(groups.map((group) => group.label)).toEqual(['Album', 'Person']);
  expect([...groups[0].querySelectorAll('option')].map((option) => option.textContent)).toEqual(['Trip']);
  expect([...groups[1].querySelectorAll('option')].map((option) => option.textContent)).toEqual(['Ada']);
  const topLevel = [...document.querySelectorAll('option')].filter((option) => !option.closest('optgroup'));
  expect(topLevel.map((option) => option.textContent)).toEqual(['theme::Travel', 'Outdoor']);
});

test('appends source paths only when showSource is enabled', () => {
  const view = render(TagOptionList, { props: { tags, showSource: true } });
  const options = [...document.querySelectorAll('option')].map((option) => option.textContent);
  const trip = options.find((text) => text.startsWith('Trip'));
  expect(trip).toContain('·');
  expect(trip).toContain('/media/Trip');
  view.unmount();

  render(TagOptionList, { props: { tags } });
  expect([...document.querySelectorAll('option')].map((option) => option.textContent)).toContain('Trip');
  expect([...document.querySelectorAll('option')].map((option) => option.textContent)).not.toContain(
    'Trip · /media/Trip'
  );
});
