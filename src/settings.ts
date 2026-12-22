import { ref, watchEffect } from "vue";
import { loadSettings, saveSettings, type Settings } from "./api";
import { locale, systemLocale } from "./i18n";

export const settings = ref<Settings>({
  language: null,
  theme: "system",
  snow: false,
  excluded: [],
});

watchEffect(() => {
  locale.value = settings.value.language ?? systemLocale();
});

watchEffect(() => {
  document.documentElement.dataset.theme = settings.value.theme;
});

export async function initSettings() {
  settings.value = await loadSettings();
}

let lastSave: Promise<void> = Promise.resolve();

/** Applies a change at once. Rejects if it could not be saved for next time. */
export function changeSettings(change: Partial<Settings>): Promise<void> {
  const next = { ...settings.value, ...change };
  settings.value = next;
  // One save at a time, so the newest choice is always the one that stays.
  lastSave = lastSave.catch(() => {}).then(() => saveSettings(next));
  return lastSave;
}
