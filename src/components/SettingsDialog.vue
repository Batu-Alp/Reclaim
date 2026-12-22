<script setup lang="ts">
import { onMounted, ref } from "vue";
import { themes, type Settings } from "../api";
import { locale, t } from "../i18n";
import { changeSettings, settings } from "../settings";

const emit = defineEmits<{ close: []; error: [error: unknown] }>();

// Languages are always shown in their own name.
const languages = [
  { value: "tr", name: "Türkçe" },
  { value: "en", name: "English" },
] as const;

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
      <fieldset>
        <legend>{{ t("settings.language") }}</legend>
        <label v-for="language in languages" :key="language.value" :lang="language.value">
          <input
            type="radio"
            name="language"
            :value="language.value"
            :checked="locale === language.value"
            @change="change({ language: language.value })"
          />
          {{ language.name }}
        </label>
      </fieldset>
      <fieldset>
        <legend>{{ t("settings.theme") }}</legend>
        <label v-for="theme in themes" :key="theme">
          <input
            type="radio"
            name="theme"
            :value="theme"
            :checked="settings.theme === theme"
            @change="change({ theme })"
          />
          {{ t(`settings.theme.${theme}`) }}
        </label>
      </fieldset>
      <button type="button" class="primary" @click="dialog!.close()">
        {{ t("settings.close") }}
      </button>
    </div>
  </dialog>
</template>
