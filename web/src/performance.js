// @ts-check

/** @typedef {{route: string, sort: string, page: string}} DiagnosticRoute */
/** @typedef {DiagnosticRoute & {id: number, browser: number, status: number, server: number | null, pool: number | null, db: number | null}} TimingSample */

/** @type {TimingSample[]} */
const recent = [];
let sequence = 0;

/**
 * Classify only known read-only catalog paths. Never retain query values,
 * search terms, names, album IDs, URLs, or response bodies.
 * @param {string} path
 * @returns {DiagnosticRoute | null}
 */
export function diagnosticRoute(path) {
  const [pathname, query] = path.split('?', 2);
  const params = new URLSearchParams(query);
  let route;
  if (pathname === '/albums') route = 'albums';
  else if (pathname === '/tags' && params.get('scope') === 'person') route = 'people';
  else if (pathname === '/tags') route = 'tags';
  else if (pathname === '/sites') route = 'sites';
  else if (/^\/sites\/\d+\/albums$/.test(pathname)) route = 'siteAlbums';
  else if (pathname === '/media') route = params.has('gallery') ? 'albumMedia' : 'media';
  else return null;
  const rawSort = params.get('sort') ?? '';
  const sort = ['name_asc', 'name_desc', 'date_asc', 'date_desc'].includes(rawSort) ? rawSort : 'default';
  return { route, sort, page: params.has('cursor') ? 'next' : 'first' };
}

/**
 * @param {string | null | undefined} header
 * @param {string} key
 * @returns {number | null}
 */
function duration(header, key) {
  const entry = header?.split(',').find((part) => part.trim().startsWith(key + ';dur='));
  if (!entry) return null;
  const value = Number(entry.split('=')[1]);
  return Number.isFinite(value) && value >= 0 ? value : null;
}

/**
 * @param {DiagnosticRoute} diagnostic
 * @param {number} browser
 * @param {number} status
 * @param {string | null | undefined} header
 */
export function recordTiming(diagnostic, browser, status, header) {
  const sample = {
    ...diagnostic,
    id: ++sequence,
    browser,
    status,
    server: duration(header, 'server'),
    pool: duration(header, 'pool'),
    db: duration(header, 'db')
  };
  recent.unshift(sample);
  if (recent.length > 12) recent.pop();
}

export function recentTimings() {
  return recent.slice();
}
