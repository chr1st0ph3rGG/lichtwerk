<script>
  import { Image, Film } from 'lucide-svelte';
  let { id, version, kind = 'image', variant = 'grid', alt = '', onready, onheaders } = $props();
  let active = $state(false);
  let loaded = $state('');
  let failed = $state(false);
  let element = $state();
  const query = $derived(onheaders ? '?duration=1' : '');
  const url = $derived('/api/preview/' + id + '/' + version + '/' + variant + query);

  $effect(() => {
    if (!element || !id) return;
    const observer = new IntersectionObserver(([record]) => {
      active = record.isIntersecting;
    }, { rootMargin: '350px' });
    observer.observe(element);
    return () => observer.disconnect();
  });

  $effect(() => {
    if (!active || !id || loaded || failed) return;
    const controller = new AbortController();
    let timer;
    let attempts = 0;
    async function check(previewUrl, fallback) {
      try {
        const response = await fetch(previewUrl, { signal: controller.signal });
        if (response.status === 200) {
          await response.blob();
          onheaders?.(response.headers);
          loaded = previewUrl;
        } else if (response.status === 202 && ++attempts < 30) {
          timer = setTimeout(() => check(previewUrl, fallback), Math.min(12000, attempts * 1400));
        } else if (fallback) {
          attempts = 0;
          check(fallback);
        } else {
          failed = true;
        }
      } catch {
        if (!controller.signal.aborted) failed = true;
      }
    }
    check(url, variant === 'video-start' ? '/api/preview/' + id + '/' + version + '/grid' + query : null);
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  });
</script>

<span class="preview" bind:this={element} aria-hidden={alt ? undefined : true}>
  {#if loaded}
    <img src={loaded} {alt} draggable="false" onload={onready} />
  {:else}
    {#if kind === 'video'}<Film size={26} strokeWidth={1.4} />{:else}<Image size={26} strokeWidth={1.4} />{/if}
  {/if}
</span>
