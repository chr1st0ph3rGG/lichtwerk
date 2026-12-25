import { expect, test } from 'vitest';
import { splitTagInput, suggestTags, validNamespace, validTagInput } from '../src/tagInput.js';

test('splits namespaced and plain tag input', () => {
  expect(splitTagInput('  person::  Ada  ')).toEqual({ namespaced: true, namespace: 'person', name: 'Ada' });
  expect(splitTagInput('  Outdoor ')).toEqual({ namespaced: false, namespace: '', name: 'Outdoor' });
});

test('validates namespace and tag input boundaries', () => {
  expect(validNamespace('person_2')).toBe(true);
  expect(validNamespace('a'.repeat(32))).toBe(true);
  expect(validNamespace('')).toBe(false);
  expect(validNamespace('a'.repeat(33))).toBe(false);
  expect(validNamespace('two words')).toBe(false);
  expect(validTagInput('person::Ada')).toBe(true);
  expect(validTagInput('Ada')).toBe(true);
  expect(validTagInput('a'.repeat(120))).toBe(true);
  expect(validTagInput('a'.repeat(121))).toBe(false);
  expect(validTagInput('person::a::b')).toBe(false);
  expect(validTagInput('two words::Ada')).toBe(false);
  expect(validTagInput('Ada\u0007')).toBe(false);
});

test('suggests matching tags, namespaces, remote pools, and create candidates', () => {
  const outdoor = { id: 3, namespace: '', name: 'Outdoor' };
  const sunset = { id: 4, namespace: '', name: 'Sunset' };
  const travel = { id: 2, namespace: 'theme', name: 'Travel' };
  const trail = { id: 5, namespace: 'theme', name: 'Trail' };
  const remote = { id: 9, namespace: '', name: 'Outlander' };
  const namespaces = ['person', 'theme', 'site'];

  expect(suggestTags('per', [], namespaces, new Set(), null)).toEqual({
    namespaces: ['person'],
    tags: [],
    create: 'per'
  });
  expect(suggestTags('out', [outdoor, sunset], namespaces, new Set(), null)).toEqual({
    namespaces: [],
    tags: [outdoor],
    create: 'out'
  });
  expect(suggestTags('Outdoor', [outdoor], namespaces, new Set(), null)).toEqual({
    namespaces: [],
    tags: [outdoor],
    create: null
  });
  expect(suggestTags('Outdoor', [outdoor], namespaces, new Set([3]), null)).toEqual({
    namespaces: [],
    tags: [],
    create: null
  });
  expect(suggestTags('out', [], namespaces, new Set(), [outdoor, remote])).toEqual({
    namespaces: [],
    tags: [outdoor, remote],
    create: 'out'
  });
  expect(suggestTags('theme::tr', [travel, trail], namespaces, new Set(), null)).toEqual({
    namespaces: [],
    tags: [trail, travel],
    create: 'theme::tr'
  });
  expect(suggestTags('THEME::Travel', [travel], namespaces, new Set(), null)).toEqual({
    namespaces: [],
    tags: [travel],
    create: null
  });
  expect(suggestTags('theme::x', [travel], namespaces, new Set([2]), null)).toEqual({
    namespaces: [],
    tags: [],
    create: 'theme::x'
  });
});

test('caps local suggestions while leaving remote pools uncapped', () => {
  const general = Array.from({ length: 25 }, (_, index) => ({ id: 100 + index, namespace: '', name: `Tag ${index}` }));
  const themed = Array.from({ length: 60 }, (_, index) => ({
    id: 200 + index,
    namespace: 'theme',
    name: `Item ${index}`
  }));

  expect(suggestTags('tag', general, [], new Set(), null).tags).toHaveLength(20);
  expect(suggestTags('tag', [], [], new Set(), general).tags).toHaveLength(25);
  expect(suggestTags('theme::', themed, [], new Set(), null).tags).toHaveLength(50);
  expect(suggestTags('theme::', [], [], new Set(), themed).tags).toHaveLength(60);
});
