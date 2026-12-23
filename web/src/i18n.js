import en from './locales/en.js';

export const locale = 'en';
export const text = en;

const numbers = new Intl.NumberFormat(locale);
const plurals = new Intl.PluralRules(locale);

export function format(message, values) {
  return message.replace(/\{(\w+)\}/g, (_, key) => values[key]);
}

export const formatNumber = (count) => numbers.format(count);

export function countLabel(messages, count) {
  return format(messages[plurals.select(count)] ?? messages.other, {
    count: formatNumber(count)
  });
}

export function mediaTitle(name) {
  const extensionStart = name.lastIndexOf('.');
  return extensionStart > 0 ? name.slice(0, extensionStart) : name;
}

export function formatDuration(seconds) {
  const total = Math.round(seconds);
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total / 60) % 60;
  const remainder = String(total % 60).padStart(2, '0');
  return hours ? hours + ':' + String(minutes).padStart(2, '0') + ':' + remainder : minutes + ':' + remainder;
}
