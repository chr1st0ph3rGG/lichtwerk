<script>
  import { text } from './i18n.js';
  import {
    Album,
    ArrowLeft,
    ChevronRight,
    Database,
    FolderOpen,
    Grid2X2,
    LogOut,
    Menu,
    Settings,
    Tag,
    Users
  } from 'lucide-svelte';
  import { route, goToParent, openTags } from './router.svelte.js';
  import TagLabel from './TagLabel.svelte';
  import BrandMark from './BrandMark.svelte';

  let { activeTag, parentLabel, authRequired, options, scan, onlogout, onopensettings, onnavigate } = $props();
  const navigation = [
    { id: 'media', label: text.media, icon: Grid2X2 },
    { id: 'albums', label: text.albums, icon: Album },
    { id: 'people', label: text.people, icon: Users },
    { id: 'tags', label: text.tags, icon: Tag },
    { id: 'import', label: text.import, icon: Database }
  ];
  const states = text.scanState;
  const page = $derived(route.page);
  let mobileMenu = $state(false);

  // A new view closes the mobile navigation menu.
  $effect(() => {
    void [route.page, route.album, route.person, route.tag, route.view];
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
  {#if activeTag}
    <button class="back" onclick={goToParent}>
      <ArrowLeft size={17} /><span class="back-label">{parentLabel}</span>
    </button>
  {/if}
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
        class:current={page === item.id}
        aria-current={page === item.id ? 'page' : undefined}
        onclick={() => onnavigate(item.id)}
      >
        <item.icon size={18} strokeWidth={1.75} />{item.label}
        {#if page === item.id}<ChevronRight class="nav-arrow" size={15} />{/if}
      </button>
    {/each}
  </nav>
  {#if options.tags.length}
    <nav class="tag-nav" aria-label={text.tags}>
      <p class="nav-title">{text.tags}</p>
      {#each options.tags.slice(0, 8) as tag (tag.id)}
        <button onclick={() => openTags(tag)}><TagLabel {tag} icon={Tag} iconSize={15} /></button>
      {/each}
    </nav>
  {/if}
  <button class="sidebar-source" onclick={() => onnavigate('import')}>
    <FolderOpen size={19} />
    <span><strong>{text.mediaSource}</strong><small>{scan ? states[scan.state] : text.checkStatus}</small></span>
  </button>
</aside>
