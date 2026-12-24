import { expect, test } from 'vitest';
import { completionPercent, formatCount, formatStorage } from '../src/storage.js';

test('formats counts with grouping and clamps invalid values', () => {
  expect(formatCount(18423)).toBe('18,423');
  expect(formatCount(0)).toBe('0');
  expect(formatCount(-5)).toBe('0');
  expect(formatCount(Number.NaN)).toBe('0');
});

test('calculates completion percentages safely', () => {
  expect(completionPercent(18423, 24500)).toBeCloseTo(75.1959, 3);
  expect(completionPercent(0, 0)).toBe(0);
  expect(completionPercent(3, 0)).toBe(0);
  expect(completionPercent(15, 10)).toBe(100);
  expect(completionPercent(-4, 10)).toBe(0);
  expect(completionPercent(Number.NaN, 10)).toBe(0);
});

test('formats storage in binary units with a finer secondary value', () => {
  expect(formatStorage(0)).toBe('0 B');
  expect(formatStorage(-100)).toBe('0 B');
  expect(formatStorage(Number.NaN)).toBe('0 B');
  expect(formatStorage(42000)).toBe('41.016 KiB (42,000 B)');
  expect(formatStorage(Math.round(12.483 * 1024 ** 3))).toBe('12.483 GiB (12,782.59 MiB)');
  expect(formatStorage(Math.round(8.214 * 1024 ** 3))).toBe('8.214 GiB (8,411.14 MiB)');
  expect(formatStorage(1024 ** 5)).toBe('1 PiB (1,024.00 TiB)');
  expect(formatStorage(1024 ** 6)).toBe('1,024 PiB (1,048,576.00 TiB)');
});
