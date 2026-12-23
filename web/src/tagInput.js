// Namespace-first tag input helpers shared by the label editor.
const NAMESPACE = /^[a-z0-9_-]+$/i;
// Reject C0 and C1 control characters in tag names.
// eslint-disable-next-line no-control-regex
const CONTROL = /[\u0000-\u001f\u007f-\u009f]/;

export function splitTagInput(value) {
  const trimmed = value.trim();
  const index = trimmed.indexOf('::');
  if (index === -1) return { namespaced: false, namespace: '', name: trimmed };
  return {
    namespaced: true,
    namespace: trimmed.slice(0, index),
    name: trimmed.slice(index + 2).trim()
  };
}

export function validNamespace(namespace) {
  return Boolean(namespace) && namespace.length <= 32 && NAMESPACE.test(namespace);
}

export function validTagInput(value) {
  const { namespaced, namespace, name } = splitTagInput(value);
  if (!name || [...name].length > 120 || name.includes('::') || CONTROL.test(name)) return false;
  if (namespaced && !validNamespace(namespace)) return false;
  return true;
}

export function suggestTags(value, tags, namespaces, assignedIds = new Set(), remoteTags = null) {
  const { namespaced, namespace, name } = splitTagInput(value);
  const needle = name.toLowerCase();
  const pool = remoteTags === null ? tags : [...tags, ...remoteTags];
  if (!namespaced) {
    const prefix = value.trim().toLowerCase();
    const namespaceOptions = namespaces.filter((entry) => entry.toLowerCase().startsWith(prefix));
    const generalTags = !prefix
      ? []
      : remoteTags !== null
        ? remoteTags.filter(
            (tag) => !assignedIds.has(tag.id) && !tag.namespace && tag.name.toLowerCase().includes(needle)
          )
        : tags
            .filter((tag) => !assignedIds.has(tag.id) && !tag.namespace && tag.name.toLowerCase().includes(needle))
            .slice(0, 20);
    const exists = pool.some((tag) => !tag.namespace && tag.name.toLowerCase() === value.trim().toLowerCase());
    const create = value.trim() && validTagInput(value) && !exists ? value.trim() : null;
    return { namespaces: namespaceOptions, tags: generalTags, create };
  }
  const wanted = namespace.toLowerCase();
  const namespaceTags =
    remoteTags !== null
      ? remoteTags.filter(
          (tag) => !assignedIds.has(tag.id) && tag.namespace === wanted && tag.name.toLowerCase().includes(needle)
        )
      : tags
          .filter(
            (tag) => !assignedIds.has(tag.id) && tag.namespace === wanted && tag.name.toLowerCase().includes(needle)
          )
          .sort((left, right) => left.name.localeCompare(right.name))
          .slice(0, 50);
  const exists = pool.some((tag) => tag.namespace === wanted && tag.name.toLowerCase() === needle);
  const create = validTagInput(value) && !exists ? wanted + '::' + name : null;
  return { namespaces: [], tags: namespaceTags, create };
}
