<script>
  import { Image, Film } from 'lucide-svelte';
  import { untrack } from 'svelte';
  let { id, version, kind = 'image', variant = 'grid', alt = '', onready, onheaders } = $props();
  let active = $state(false);
  let loaded = $state(null);
  let failedUrl = $state('');
  let element = $state();
  const query = $derived(onheaders ? '?duration=1' : '');
  const url = $derived('/api/preview/' + id + '/' + version + '/' + variant + query);
  const imageUrl = $derived(loaded?.requestUrl === url ? loaded.objectUrl : '');

  $effect(() => {
    if (!element || !id) return;
    const observer = new IntersectionObserver(
      ([record]) => {
        active = record.isIntersecting;
      },
      { rootMargin: '350px' }
    );
    observer.observe(element);
    return () => observer.disconnect();
  });

  $effect(() => {
    if (!imageUrl) return;
    const objectUrl = imageUrl;
    return () => URL.revokeObjectURL(objectUrl);
  });

  $effect(() => {
    const requestUrl = url;
    const previous = untrack(() => loaded);
    if (previous && previous.requestUrl !== requestUrl) loaded = null;
    if (!active || !id || imageUrl || failedUrl === requestUrl) return;
    const controller = new AbortController();
    let timer;
    let attempts = 0;
    async function check(previewUrl, fallback) {
      try {
        const response = await fetch(previewUrl, { signal: controller.signal });
        if (response.status === 200) {
          const blob = await response.blob();
          if (controller.signal.aborted) return;
          onheaders?.(response.headers);
          loaded = { requestUrl, objectUrl: URL.createObjectURL(blob) };
        } else if (response.status === 202 && ++attempts < 30) {
          timer = setTimeout(() => check(previewUrl, fallback), Math.min(12000, attempts * 1400));
        } else if (fallback) {
          attempts = 0;
          check(fallback);
        } else {
          failedUrl = requestUrl;
        }
      } catch {
        if (!controller.signal.aborted) failedUrl = requestUrl;
      }
    }
    check(requestUrl, variant === 'video-start' ? '/api/preview/' + id + '/' + version + '/grid' + query : null);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  });
</script>

<span class="preview" data-variant={variant} bind:this={element} aria-hidden={alt ? undefined : true}>
  {#if imageUrl}
    <img src={imageUrl} {alt} draggable="false" onload={onready} />
  {:else}
    {#if kind === 'video'}<Film size={26} strokeWidth={1.4} />{:else}<Image size={26} strokeWidth={1.4} />{/if}
  {/if}
</span>
