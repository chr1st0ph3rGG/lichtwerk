// Remembers a person's profile listing while one of their albums is open so
// returning from the album restores its filters, loaded pages, and scroll.
export const profileView = $state({
  person: null,
  url: '',
  path: '',
  items: [],
  next: null,
  scroll: null,
});

export function resetProfileView() {
  Object.assign(profileView, {
    person: null,
    url: '',
    path: '',
    items: [],
    next: null,
    scroll: null,
  });
}
