<script>
  import { Image } from 'lucide-svelte';
  import { untrack } from 'svelte';
  import { cachedPreview, previewCache, rememberPreview } from './previewCache.svelte.js';
  let { id, revision = 0, initials = '', site = null } = $props();
  let active = $state(false);
  let loaded = $state(null);
  let element = $state();
  const url = $derived(
    site === null || site === undefined
      ? `/api/tags/${id}/cover?revision=${revision}`
      : `/api/tags/${id}/cover?site=${site}&revision=${revision}`
  );
  const thumbnail = $derived(
    loaded?.requestUrl === url && loaded.revision === previewCache.revision ? loaded.objectUrl : ''
  );

  $effect(() => {
    if (!element) return;
    const observer = new IntersectionObserver(([entry]) => (active = entry.isIntersecting), { rootMargin: '250px' });
    observer.observe(element);
    return () => observer.disconnect();
  });

  $effect(() => {
    if (!thumbnail) return;
    const objectUrl = thumbnail;
    return () => URL.revokeObjectURL(objectUrl);
  });

  $effect(() => {
    const requestUrl = url;
    const generation = previewCache.revision;
    const previous = untrack(() => loaded);
    if (previous && (previous.requestUrl !== requestUrl || previous.revision !== generation)) loaded = null;
    if (!active || !id || thumbnail) return;
    const request = new AbortController();
    let timer;
    let attempts = 0;
    async function fetchCover() {
      try {
        const cached = cachedPreview(requestUrl);
        if (cached) {
          loaded = { requestUrl, revision: generation, objectUrl: URL.createObjectURL(cached.blob) };
          return;
        }
        const response = await fetch(requestUrl, { signal: request.signal });
        if (request.signal.aborted || generation !== previewCache.revision) return;
        if (response.status === 202 && ++attempts < 20) {
          timer = setTimeout(fetchCover, Math.min(8000, attempts * 1000));
        } else if (response.ok && response.headers.get('content-type')?.startsWith('image/')) {
          const image = await response.blob();
          if (!request.signal.aborted && generation === previewCache.revision) {
            rememberPreview(requestUrl, image, response.headers, generation);
            loaded = { requestUrl, revision: generation, objectUrl: URL.createObjectURL(image) };
          }
        }
      } catch {
        // The placeholder also covers unavailable files.
      }
    }
    fetchCover();
    return () => {
      request.abort();
      clearTimeout(timer);
    };
  });
</script>

<span class="preview tag-thumbnail" bind:this={element} aria-hidden="true">
  {#if thumbnail}<img src={thumbnail} alt="" draggable="false" />
  {:else if initials}<strong>{initials}</strong>
  {:else}<Image size={26} strokeWidth={1.4} />{/if}
</span>
