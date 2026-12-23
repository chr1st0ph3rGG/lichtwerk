import { Album, Cake, CalendarClock, Globe, User } from 'lucide-svelte';

// Per-namespace look for tags. Add an entry here to replace another
// `namespace::` prefix with an icon and give its chips a pastel tone:
// `icon` is a lucide component, `labelKey` names the locale string used for
// the accessible label and native select group, and `tone` picks the
// `--tag-tone-<tone>-bg/line/ink` variables defined in style.css.
// Namespaces are stored lowercase, so `releaseDate::` resolves to `releasedate`.
export const tagNamespaces = {
  album: { icon: Album, labelKey: 'albumTag', tone: 'green' },
  releasedate: { icon: CalendarClock, labelKey: 'releaseDateTag', tone: 'blue' },
  site: { icon: Globe, labelKey: 'siteTag', tone: 'violet' },
  person: { icon: User, labelKey: 'person', tone: 'amber' },
  age: { icon: Cake, labelKey: 'ageTag', tone: 'rose' }
};

export function tagNamespaceStyle(namespace) {
  return namespace ? (tagNamespaces[namespace.toLowerCase()] ?? null) : null;
}

export function tagTone(namespace) {
  return tagNamespaceStyle(namespace)?.tone ?? null;
}

export function tagNamespaceLabel(namespace, text) {
  const style = tagNamespaceStyle(namespace);
  if (!style) return namespace;
  return text[style.labelKey] ?? namespace;
}

// Native <option> elements cannot hold an icon, so styled namespaces become
// an <optgroup> with the namespace as its label and the plain tag name inside.
export function tagOptionGroups(tags) {
  const groups = [];
  const byKey = new Map();
  for (const tag of tags) {
    const style = tagNamespaceStyle(tag.namespace);
    const key = style ? tag.namespace.toLowerCase() : '';
    let group = byKey.get(key);
    if (!group) {
      group = { key, labelKey: style?.labelKey ?? null, tags: [] };
      byKey.set(key, group);
      groups.push(group);
    }
    group.tags.push(tag);
  }
  return groups;
}
