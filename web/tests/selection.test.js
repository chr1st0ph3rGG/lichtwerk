import { expect, test, vi } from 'vitest';
import { createSelection } from '../src/selection.svelte.js';

const items = [{ id: 1 }, { id: 2 }, { id: 3 }];

test('toggles items and records the anchor for extend selection', () => {
  const selection = createSelection();
  expect(selection.active).toBe(false);
  expect([...selection.ids]).toEqual([]);

  selection.start();
  expect(selection.active).toBe(true);
  selection.select(items, items[1], false);
  selection.select(items, items[2], false);
  expect([...selection.ids]).toEqual([2, 3]);
  selection.select(items, items[1], false);
  expect([...selection.ids]).toEqual([3]);

  selection.clear();
  selection.select(items, items[0], false);
  selection.select(items, items[2], true);
  expect([...selection.ids]).toEqual([1, 2, 3]);
});

test('selects loaded items and clears the whole selection on stop', () => {
  const selection = createSelection();
  selection.start();
  selection.selectLoaded(items);
  expect(selection.ids.has(1) && selection.ids.has(2) && selection.ids.has(3)).toBe(true);
  selection.stop();
  expect(selection.active).toBe(false);
  expect(selection.ids.size).toBe(0);
});

test('handles keyboard shortcuts only while active and outside editable fields', () => {
  const selection = createSelection();
  const event = { key: 'a', ctrlKey: true, metaKey: false, target: { closest: () => null }, preventDefault: vi.fn() };
  selection.handleKey(event, items);
  expect(selection.ids.size).toBe(0);
  expect(event.preventDefault).not.toHaveBeenCalled();

  selection.start();
  selection.handleKey(event, items);
  expect([...selection.ids]).toEqual([1, 2, 3]);
  expect(event.preventDefault).toHaveBeenCalled();

  const editable = {
    key: 'a',
    ctrlKey: true,
    metaKey: false,
    target: { closest: () => ({}) },
    preventDefault: vi.fn()
  };
  selection.clear();
  selection.handleKey(editable, items);
  expect(selection.ids.size).toBe(0);
  expect(editable.preventDefault).not.toHaveBeenCalled();

  selection.select(items, items[0], false);
  selection.handleKey({ key: 'Escape', target: { closest: () => null } }, items);
  expect(selection.active).toBe(false);
  expect(selection.ids.size).toBe(0);
});
