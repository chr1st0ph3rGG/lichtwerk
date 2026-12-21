// Remembers the people directory while a profile is open so returning to
// "All people" restores its letter filter, search, sort, and scroll position.
export const peopleDirectory = $state({
  initial: '',
  query: '',
  sort: '',
  entries: [],
  next: null,
  scanRevision: -1,
  scroll: null,
});

export function resetPeopleDirectory() {
  Object.assign(peopleDirectory, {
    initial: '',
    query: '',
    sort: '',
    entries: [],
    next: null,
    scanRevision: -1,
    scroll: null,
  });
}
