import en from './locales/en.js';

export const locale = 'en';
export const text = en;

const numbers = new Intl.NumberFormat(locale);
const plurals = new Intl.PluralRules(locale);

export function format(message, values) {
  return message.replace(/\{(\w+)\}/g, (_, key) => values[key]);
}

export const formatNumber = count => numbers.format(count);

export function countLabel(messages, count) {
  return format(messages[plurals.select(count)] ?? messages.other, {
    count: formatNumber(count),
  });
}
