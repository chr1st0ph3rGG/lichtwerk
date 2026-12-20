<script>
  import { Image, Film } from 'lucide-svelte';
  let { id, version, kind = 'image', variant = 'grid', alt = '' } = $props();
  let active = $state(false);
  let loaded = $state(false);
  let failed = $state(false);
  let element = $state();
  let url = $derived(`/api/preview/${id}/${version}/${variant}`);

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
    async function check() {
      try {
        const response = await fetch(url, { signal: controller.signal });
        if (response.status === 200) {
          await response.blob();
          loaded = true;
        } else if (response.status === 202 && ++attempts < 30) {
          timer = setTimeout(check, Math.min(12000, attempts * 1400));
        } else {
          failed = true;
        }
      } catch {
        if (!controller.signal.aborted) failed = true;
      }
    }
    check();
    return () => {
      clearTimeout(timer);
      controller.abort();
    };
  });
</script>

<span class="preview" bind:this={element} aria-hidden={alt ? undefined : true}>
  {#if loaded}
    <img src={url} {alt} draggable="false" />
  {:else}
    {#if kind === 'video'}<Film size={26} strokeWidth={1.4} />{:else}<Image size={26} strokeWidth={1.4} />{/if}
  {/if}
</span>
