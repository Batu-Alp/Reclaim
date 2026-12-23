<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { version } from "../../package.json";
import { pickFolder, themes, type Settings } from "../api";
import { locale, t } from "../i18n";
import { changeSettings, settings } from "../settings";
import { useSnowPause } from "../snow";

const emit = defineEmits<{ close: []; error: [error: unknown] }>();

// Languages are always shown in their own name.
const languages = [
  { value: "tr", name: "Türkçe" },
  { value: "en", name: "English" },
] as const;

const windowsTheme = matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
const shownTheme = computed(() =>
  settings.value.theme === "system" ? windowsTheme : settings.value.theme,
);

const dialog = ref<HTMLDialogElement>();
onMounted(() => dialog.value!.showModal());

const pause = useSnowPause();
const snowHint = computed(() =>
  settings.value.snow && pause.value && pause.value !== "minimized"
    ? t(`settings.snow.${pause.value}`)
    : t("settings.snow.hint"),
);

const triedDrive = ref(false);

async function addExcluded() {
  try {
    const path = await pickFolder();
    if (!path) return;
    // A drive has no folder around it that a scan could skip it in.
    triedDrive.value = /^[a-z]:\\?$/i.test(path);
    const { excluded } = settings.value;
    const isKnown = excluded.some((known) => known.toLowerCase() === path.toLowerCase());
    if (!triedDrive.value && !isKnown) change({ excluded: [...excluded, path] });
  } catch (error) {
    emit("error", error);
  }
}

function removeExcluded(path: string) {
  change({ excluded: settings.value.excluded.filter((known) => known !== path) });
}

function change(value: Partial<Settings>) {
  changeSettings(value).catch((error) => emit("error", error));
}
</script>

<template>
  <!-- The dialog has no padding, so a click on it is a click on the backdrop. -->
  <dialog
    ref="dialog"
    class="settings"
    aria-labelledby="settings-title"
    @close="emit('close')"
    @click.self="dialog!.close()"
  >
    <div class="settings-body">
      <h2 id="settings-title">{{ t("settings.title") }}</h2>
      <fieldset class="languages">
        <legend>{{ t("settings.language") }}</legend>
        <label v-for="language in languages" :key="language.value" :lang="language.value">
          <input
            type="radio"
            name="language"
            :value="language.value"
            :checked="locale === language.value"
            @change="change({ language: language.value })"
          />
          <span>{{ language.name }}</span>
        </label>
      </fieldset>
      <fieldset class="themes">
        <legend>{{ t("settings.theme") }}</legend>
        <label v-for="theme in themes" :key="theme">
          <!-- Not @change: the Windows theme starts checked, and picking it must count. -->
          <input
            type="radio"
            name="theme"
            :value="theme"
            :checked="shownTheme === theme"
            @click="change({ theme })"
          />
          <span class="preview" aria-hidden="true">
            <span :class="theme"><i /><i /><i /></span>
          </span>
          <span>{{ t(`settings.theme.${theme}`) }}</span>
        </label>
      </fieldset>
      <fieldset>
        <legend>{{ t("settings.excluded") }}</legend>
        <p class="muted">{{ t("settings.excluded.hint") }}</p>
        <ul v-if="settings.excluded.length > 0" class="excluded">
          <li v-for="path in settings.excluded" :key="path">
            <span class="path" :title="path">{{ path }}</span>
            <button
              type="button"
              class="quiet icon-button"
              :title="t('settings.excluded.remove', { name: path })"
              :aria-label="t('settings.excluded.remove', { name: path })"
              @click="removeExcluded(path)"
            >
              <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                <path d="M4 4l8 8M12 4l-8 8" />
              </svg>
            </button>
          </li>
        </ul>
        <p v-if="triedDrive" class="warning" role="status">{{ t("settings.excluded.drive") }}</p>
        <button type="button" class="add" @click="addExcluded">
          {{ t("settings.excluded.add") }}
        </button>
      </fieldset>
      <label class="snow-setting">
        <svg viewBox="0 0 24 24" width="24" height="24" aria-hidden="true">
          <g v-for="angle in [0, 60, 120, 180, 240, 300]" :key="angle" :transform="`rotate(${angle} 12 12)`">
            <path d="M12 12V2M9.4 3.9L12 6.5l2.6-2.6" />
          </g>
        </svg>
        <span id="snow-label">{{ t("settings.snow") }}</span>
        <input
          type="checkbox"
          role="switch"
          name="snow"
          aria-labelledby="snow-label"
          aria-describedby="snow-hint"
          :checked="settings.snow"
          @change="change({ snow: !settings.snow })"
        />
        <span id="snow-hint" class="muted">{{ snowHint }}</span>
      </label>
      <div class="settings-foot">
        <span class="muted">Reclaim {{ version }}</span>
        <button type="button" class="primary" @click="dialog!.close()">
          {{ t("settings.close") }}
        </button>
      </div>
    </div>
  </dialog>
</template>
