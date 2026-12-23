import { expect, test } from 'vitest';
import { text } from '../src/i18n.js';
import { countLabel, format, formatDuration, formatNumber, mediaTitle } from '../src/i18n.js';
import { tagNamespaceLabel, tagNamespaceStyle, tagOptionGroups, tagTone } from '../src/tagAppearance.js';

test('resolves namespace styling case-insensitively and falls back for unknown namespaces', () => {
  expect(tagNamespaceStyle('ReleaseDate')).toMatchObject({ labelKey: 'releaseDateTag', tone: 'blue' });
  expect(tagNamespaceStyle('')).toBeNull();
  expect(tagNamespaceStyle(null)).toBeNull();
  expect(tagNamespaceStyle('theme')).toBeNull();
  expect(tagTone('album')).toBe('green');
  expect(tagTone('theme')).toBeNull();
  expect(tagNamespaceLabel('album', text)).toBe('Album');
  expect(tagNamespaceLabel('theme', text)).toBe('theme');
  expect(tagNamespaceLabel('album', {})).toBe('album');
});

test('groups general tags first and styled namespaces in encounter order', () => {
  const travel = { id: 1, name: 'Travel', namespace: 'theme' };
  const trip = { id: 2, name: 'Trip', namespace: 'album' };
  const outdoor = { id: 3, name: 'Outdoor', namespace: '' };
  const ada = { id: 4, name: 'Ada', namespace: 'person' };
  const autumn = { id: 5, name: 'Autumn', namespace: 'album' };

  expect(tagOptionGroups([travel, trip, outdoor, ada, autumn])).toEqual([
    { key: '', labelKey: null, tags: [travel, outdoor] },
    { key: 'album', labelKey: 'albumTag', tags: [trip, autumn] },
    { key: 'person', labelKey: 'person', tags: [ada] }
  ]);
});

test('formats messages, counts, media titles, and durations', () => {
  expect(format('Hello {name}, you have {count} new', { name: 'Ada', count: 2 })).toBe('Hello Ada, you have 2 new');
  expect(formatNumber(1234)).toBe('1,234');
  expect(countLabel({ one: '{count} item', other: '{count} items' }, 1)).toBe('1 item');
  expect(countLabel({ one: '{count} item', other: '{count} items' }, 2)).toBe('2 items');
  expect(countLabel({ other: '{count} items' }, 1)).toBe('1 items');
  expect(mediaTitle('photo.jpg')).toBe('photo');
  expect(mediaTitle('.hidden')).toBe('.hidden');
  expect(mediaTitle('noext')).toBe('noext');
  expect(formatDuration(65)).toBe('1:05');
  expect(formatDuration(3661)).toBe('1:01:01');
  expect(formatDuration(59.6)).toBe('1:00');
});
