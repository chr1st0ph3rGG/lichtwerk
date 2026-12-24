// Keep recently viewed images across virtual-grid and route remounts. The
// HTTP cache still revalidates after a reload; nothing is persisted here.
const MAX_BYTES = 64 * 1024 * 1024;
const MAX_ENTRIES = 512;
const TTL = 5 * 60 * 1000;
const entries = new Map();
let bytes = 0;

export const previewCache = $state({ revision: 0 });

function remove(url, entry) {
  entries.delete(url);
  bytes -= entry.blob.size;
}

export function cachedPreview(url) {
  const entry = entries.get(url);
  if (!entry) return undefined;
  if (entry.expires <= Date.now()) {
    remove(url, entry);
    return undefined;
  }
  entries.delete(url);
  entries.set(url, entry);
  return entry;
}

export function rememberPreview(url, blob, headers, revision) {
  if (
    revision !== previewCache.revision ||
    blob.size > MAX_BYTES ||
    headers.get('cache-control')?.includes('no-store')
  ) {
    return;
  }
  // A poster can be ready before video metadata has been published. Retry
  // on the next mount rather than retaining a response without duration.
  if (url.endsWith('?duration=1')) {
    const duration = Number(headers.get('x-video-duration'));
    if (!Number.isFinite(duration) || duration <= 0) return;
  }
  const previous = entries.get(url);
  if (previous) remove(url, previous);
  entries.set(url, { blob, headers, expires: Date.now() + TTL });
  bytes += blob.size;
  while (entries.size > MAX_ENTRIES || bytes > MAX_BYTES) {
    const [oldest, entry] = entries.entries().next().value;
    remove(oldest, entry);
  }
}

export function invalidatePreviews() {
  entries.clear();
  bytes = 0;
  previewCache.revision += 1;
}
