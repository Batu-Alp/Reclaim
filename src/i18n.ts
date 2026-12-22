import { computed, ref, watchEffect } from "vue";
import { messages, type Locale, type MessageKey } from "./messages";

const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** WebView2 reports the Windows display language here. */
export const systemLocale = (): Locale =>
  navigator.language.toLowerCase().startsWith("tr") ? "tr" : "en";

/** Set from the user's settings, see settings.ts. */
export const locale = ref<Locale>(systemLocale());

watchEffect(() => {
  document.documentElement.lang = locale.value;
});

export function t(key: MessageKey, values: Record<string, string | number> = {}): string {
  return messages[locale.value][key].replace(/\{(\w+)\}/g, (placeholder, name: string) =>
    String(values[name] ?? placeholder),
  );
}

const integer = computed(() => new Intl.NumberFormat(locale.value));
const decimal = computed(
  () =>
    new Intl.NumberFormat(locale.value, { minimumFractionDigits: 1, maximumFractionDigits: 1 }),
);
const date = computed(() => new Intl.DateTimeFormat(locale.value, { dateStyle: "medium" }));

const dateTime = computed(
  () => new Intl.DateTimeFormat(locale.value, { dateStyle: "medium", timeStyle: "short" }),
);

export const formatDateTime = (unixMs: number) => dateTime.value.format(unixMs);

export const formatNumber = (value: number) => integer.value.format(value);

/** Uses 1024-based units, like File Explorer. */
export function formatSize(bytes: number): string {
  let value = bytes;
  let unit = 0;
  // 1023.95 would be rounded up to "1024.0".
  while (value >= 1023.95 && unit < UNITS.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const number = unit === 0 ? integer.value.format(value) : decimal.value.format(value);
  return `${number} ${UNITS[unit]}`;
}

/** Files without a usable date report a time before 1980, the oldest FAT date. */
export function formatDate(unixMs: number): string {
  return unixMs < Date.UTC(1980, 0, 1) ? "–" : date.value.format(unixMs);
}
