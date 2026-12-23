// Listing state for the People, Sites, and Tags directories. Browser history
// restores the view from the URL; these snapshots preserve local search, sort,
// loaded pages, and the scroll target while a child view is open.
function blankDirectory() {
  return {
    query: '',
    scope: '',
    initial: '',
    sort: '',
    entries: [],
    next: null,
    scanRevision: -1,
    scroll: null
  };
}

const people = $state(blankDirectory());
const sites = $state(blankDirectory());
const tags = $state(blankDirectory());

export const peopleDirectory = people;
export const sitesDirectory = sites;
export const tagDirectory = tags;

export function resetPeopleDirectory() {
  Object.assign(people, blankDirectory());
}

export function resetSitesDirectory() {
  Object.assign(sites, blankDirectory());
}

export function resetTagDirectory() {
  Object.assign(tags, blankDirectory());
}

export function resetDirectories() {
  resetPeopleDirectory();
  resetSitesDirectory();
  resetTagDirectory();
}
