import { fireEvent, render, screen } from '@testing-library/svelte';
import { expect, test, vi } from 'vitest';
import BulkTagEditor from '../src/BulkTagEditor.svelte';
import LabelEditor from '../src/LabelEditor.svelte';
import TagLabel from '../src/TagLabel.svelte';
import { resetTagStore, tagStore } from '../src/tagStore.svelte.js';

const album = { id: 3, name: 'Trip', namespace: 'album' };
const travel = { id: 12, name: 'Travel', namespace: 'theme' };

test('renders a configured namespace with an icon, accessible label, and tone instead of its prefix', () => {
  const { container } = render(TagLabel, { tag: album });
  const label = container.querySelector('.tag-label');
  expect(label.dataset.tagTone).toBe('green');
  expect(label.querySelector('svg')).toBeTruthy();
  expect(label.querySelector('.sr-only').textContent.trim()).toBe('Album');
  expect(label.textContent).not.toContain('album::');
});

test.each([
  [{ id: 21, name: 'Release', namespace: 'releasedate' }, 'Release date', 'blue', 'lucide-calendar-clock'],
  [{ id: 22, name: 'Example', namespace: 'site' }, 'Site', 'violet', 'lucide-globe'],
  [{ id: 23, name: 'Ada', namespace: 'person' }, 'Person', 'amber', 'lucide-user'],
  [{ id: 24, name: '1990s', namespace: 'age' }, 'Age', 'rose', 'lucide-cake']
])('renders the %s namespace with its icon, label, and tone', (tag, labelText, tone, iconClass) => {
  const { container } = render(TagLabel, { tag });
  const label = container.querySelector('.tag-label');
  expect(label.dataset.tagTone).toBe(tone);
  expect(label.querySelector('svg.' + iconClass)).toBeTruthy();
  expect(label.querySelector('.sr-only').textContent.trim()).toBe(labelText);
  expect(label.textContent).not.toContain('::');
});

test('keeps the namespace prefix for namespaces without custom styling', () => {
  const { container } = render(TagLabel, { tag: travel });
  const label = container.querySelector('.tag-label');
  expect(label.dataset.tagTone).toBeUndefined();
  expect(label.querySelector('svg')).toBeNull();
  expect(label.textContent).toBe('theme::Travel');
});

test('styles album tag chips in the label editor', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(() => Response.json({ inferred_person: null, people: [], tags: [album] }))
  );
  resetTagStore();
  tagStore.options = { people: [], albums: [], tags: [album, travel] };
  render(LabelEditor, {
    props: { target: 'asset', id: 8 }
  });

  const chip = await screen.findByRole('button', { name: 'Album Trip' });
  expect(chip.closest('.chip').dataset.tagTone).toBe('green');
  expect(chip.querySelector('svg')).toBeTruthy();
  expect(screen.queryByText(/album::/)).toBeNull();
});

test('shows album tags with the album icon in the bulk tag editor', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(() => Response.json({ changed: 1 }))
  );
  resetTagStore();
  tagStore.options = { people: [], albums: [], tags: [album] };
  render(BulkTagEditor, {
    ids: [7],
    onapplied: vi.fn(),
    onclose: vi.fn()
  });

  const choice = screen.getByRole('checkbox', { name: 'Album Trip' });
  expect(choice.closest('label').textContent).not.toContain('album::');
  await fireEvent.click(choice);
  const chip = screen.getByRole('button', { name: 'Album Trip' });
  expect(chip.dataset.tagTone).toBe('green');
  expect(chip.querySelector('svg')).toBeTruthy();
});
