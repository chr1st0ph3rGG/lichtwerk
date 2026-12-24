// @ts-check

const UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
const countFormat = new Intl.NumberFormat('en-US');

/** @param {number} value */
export function formatCount(value) {
  const count = Number.isFinite(value) ? Math.max(0, Math.round(value)) : 0;
  return countFormat.format(count);
}

/**
 * @param {number} generated
 * @param {number} total
 */
export function completionPercent(generated, total) {
  if (!Number.isFinite(total) || total <= 0) return 0;
  const value = Number.isFinite(generated) ? Math.max(0, generated) : 0;
  return Math.min(100, (value / total) * 100);
}

/**
 * Format storage bytes with binary units and a finer accompanying value.
 * @param {number} bytes
 */
export function formatStorage(bytes) {
  const safe = Number.isFinite(bytes) && bytes > 0 ? bytes : 0;
  if (safe < 1024) return `${formatCount(safe)} B`;
  const index = Math.min(Math.floor(Math.log(safe) / Math.log(1024)), UNITS.length - 1);
  const value = safe / 1024 ** index;
  const primary = `${new Intl.NumberFormat('en-US', { maximumFractionDigits: 3 }).format(value)} ${UNITS[index]}`;
  const smallerIndex = index - 1;
  const digits = smallerIndex === 0 ? 0 : 2;
  const smaller = new Intl.NumberFormat('en-US', {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits
  }).format(safe / 1024 ** smallerIndex);
  return `${primary} (${smaller} ${UNITS[smallerIndex]})`;
}
