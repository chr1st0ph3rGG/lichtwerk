<script>
  import { text } from './i18n.js';
  import { Album, ChevronRight, FolderOpen, Globe, Grid2X2, LogOut, Menu, Settings, Tag, Users } from 'lucide-svelte';
  import { route } from './router.svelte.js';
  import BrandMark from './BrandMark.svelte';

  let { authRequired, scan, onlogout, onopensettings, onnavigate } = $props();
  const navigation = [
    { id: 'media', label: text.media, icon: Grid2X2 },
    { id: 'albums', label: text.albums, icon: Album },
    { id: 'people', label: text.people, icon: Users },
    { id: 'sites', label: text.sites, icon: Globe },
    { id: 'tags', label: text.tags, icon: Tag }
  ];
  const states = text.scanState;
  const page = $derived(route.page);
  // An open album detail page belongs to the Albums section, including a
  // site-scoped album below /sites/{site}/albums/{album}.
  const active = $derived(route.album !== null ? 'albums' : page);
  let mobileMenu = $state(false);

  // A new view closes the mobile navigation menu.
  $effect(() => {
    void [route.page, route.album, route.site, route.person, route.tag, route.view];
    mobileMenu = false;
  });
</script>

<header class="topbar">
  <button
    class="icon-button mobile-toggle"
    aria-label={text.openMenu}
    aria-expanded={mobileMenu}
    onclick={() => (mobileMenu = !mobileMenu)}
  >
    <Menu size={21} />
  </button>
  <button class="brand" onclick={() => onnavigate('media')}><BrandMark size={36} />Lichtwerk</button>
  <div class="topbar-actions">
    <button
      class="icon-button"
      title={text.settings}
      aria-label={text.openSettings}
      aria-haspopup="dialog"
      onclick={onopensettings}
    >
      <Settings size={18} />
    </button>
    {#if authRequired}<button
        class="icon-button logout"
        title={text.signOut}
        aria-label={text.signOut}
        onclick={onlogout}
      >
        <LogOut size={18} />
      </button>{/if}
  </div>
</header>

<aside class="sidebar" class:mobile-open={mobileMenu}>
  <nav aria-label={text.library}>
    <p class="nav-title">{text.library}</p>
    {#each navigation as item (item.id)}
      <button
        class:current={active === item.id}
        aria-current={active === item.id ? 'page' : undefined}
        onclick={() => onnavigate(item.id)}
      >
        <item.icon size={18} strokeWidth={1.75} />{item.label}
        {#if active === item.id}<ChevronRight class="nav-arrow" size={15} />{/if}
      </button>
    {/each}
  </nav>
  <button class="sidebar-source" onclick={() => onnavigate('import')}>
    <FolderOpen size={19} />
    <span><strong>{text.mediaSource}</strong><small>{scan ? states[scan.state] : text.checkStatus}</small></span>
  </button>
</aside>
