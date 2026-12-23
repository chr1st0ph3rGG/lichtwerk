<script>
  import { Image } from 'lucide-svelte';
  let { id, revision = 0, initials = '', site = null } = $props();
  let active = $state(false);
  let thumbnail = $state('');
  let element = $state();

  $effect(() => {
    if (!element) return;
    const observer = new IntersectionObserver(([entry]) => (active = entry.isIntersecting), { rootMargin: '250px' });
    observer.observe(element);
    return () => observer.disconnect();
  });

  $effect(() => {
    const url =
      site === null || site === undefined
        ? `/api/tags/${id}/cover?revision=${revision}`
        : `/api/tags/${id}/cover?site=${site}&revision=${revision}`;
    thumbnail = '';
    if (!active || !id) return;
    const request = new AbortController();
    let objectUrl;
    let timer;
    let attempts = 0;
    async function fetchCover() {
      try {
        const response = await fetch(url, { signal: request.signal });
        if (response.status === 202 && ++attempts < 20) {
          timer = setTimeout(fetchCover, Math.min(8000, attempts * 1000));
        } else if (response.ok && response.headers.get('content-type')?.startsWith('image/')) {
          const image = await response.blob();
          if (!request.signal.aborted) {
            objectUrl = URL.createObjectURL(image);
            thumbnail = objectUrl;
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
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  });
</script>

<span class="preview tag-thumbnail" bind:this={element} aria-hidden="true">
  {#if thumbnail}<img src={thumbnail} alt="" draggable="false" />
  {:else if initials}<strong>{initials}</strong>
  {:else}<Image size={26} strokeWidth={1.4} />{/if}
</span>
