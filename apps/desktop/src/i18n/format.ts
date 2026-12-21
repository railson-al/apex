import { type Locale, useLocale } from ".";

export const formatNumber = (locale: Locale, n: number): string => new Intl.NumberFormat(locale).format(n);

/** "1,6 GB", "340 MB". Sizes are binary-free decimal units, as the OS file manager shows them. */
export function formatBytes(locale: Locale, bytes: number): string {
  const units = [
    ["byte", 1],
    ["kilobyte", 1e3],
    ["megabyte", 1e6],
    ["gigabyte", 1e9],
    ["terabyte", 1e12],
  ] as const;
  let pick: (typeof units)[number] = units[0];
  for (const u of units) if (bytes >= u[1]) pick = u;
  return new Intl.NumberFormat(locale, {
    style: "unit",
    unit: pick[0],
    unitDisplay: "short",
    maximumFractionDigits: pick[1] >= 1e9 ? 1 : 0,
    minimumFractionDigits: pick[1] >= 1e9 ? 1 : 0,
  }).format(bytes / pick[1]);
}

/** "45 s", "4 min", "2 h", "3 d". */
export function formatSeconds(locale: Locale, seconds: number): string {
  const [unit, value] =
    seconds < 60
      ? (["second", seconds] as const)
      : seconds < 3600
        ? (["minute", Math.round(seconds / 60)] as const)
        : seconds < 86400
          ? (["hour", Math.round(seconds / 3600)] as const)
          : (["day", Math.round(seconds / 86400)] as const);
  return new Intl.NumberFormat(locale, { style: "unit", unit, unitDisplay: "short" }).format(value);
}

/** Time elapsed since `then`, as a short unit string ("6 min"), for sentences like "opened {ago} ago". */
export const formatAgo = (locale: Locale, then: number, now = Date.now()): string =>
  formatSeconds(locale, Math.max(0, Math.round((now - then) / 1000)));

export const formatTime = (locale: Locale, ms: number): string =>
  new Intl.DateTimeFormat(locale, { timeStyle: "short" }).format(ms);

export const formatDate = (locale: Locale, ms: number): string =>
  new Intl.DateTimeFormat(locale, { dateStyle: "medium" }).format(ms);

export function useFormat() {
  const locale = useLocale();
  return {
    number: (n: number) => formatNumber(locale, n),
    bytes: (n: number) => formatBytes(locale, n),
    seconds: (n: number) => formatSeconds(locale, n),
    ago: (then: number) => formatAgo(locale, then),
    time: (ms: number) => formatTime(locale, ms),
    date: (ms: number) => formatDate(locale, ms),
  };
}
