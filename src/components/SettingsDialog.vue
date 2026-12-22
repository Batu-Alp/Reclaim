<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { themes, type Settings } from "../api";
import { locale, t } from "../i18n";
import { changeSettings, settings } from "../settings";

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
      <button type="button" class="primary" @click="dialog!.close()">
        {{ t("settings.close") }}
      </button>
    </div>
  </dialog>
</template>
