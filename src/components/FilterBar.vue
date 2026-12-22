<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { categories, type Category, type Filter } from "../api";
import { formatSize, t } from "../i18n";

defineProps<{ files: boolean }>();
const filter = defineModel<Filter>({ required: true });

const MB = 1024 ** 2;
const DAY_MS = 24 * 60 * 60 * 1000;
const sizes = [10 * MB, 100 * MB, 1024 * MB, 10 * 1024 * MB];
const ages = {
  last30Days: { days: 30, newer: true },
  over6Months: { days: 183, newer: false },
  over1Year: { days: 365, newer: false },
  over2Years: { days: 730, newer: false },
};
type Age = keyof typeof ages;
const ageNames = Object.keys(ages) as Age[];

// The model stores a point in time, so the matching option is found by age.
function ageOf({ modifiedAfter, modifiedBefore }: Filter): Age | "" {
  const time = modifiedAfter ?? modifiedBefore;
  if (time === undefined) return "";
  const days = (Date.now() - time) / DAY_MS;
  const newer = modifiedAfter !== undefined;
  return ageNames.find((n) => ages[n].newer === newer && Math.abs(ages[n].days - days) < 2) ?? "";
}

const category = ref<Category | "">(filter.value.category ?? "");
const minSize = ref<number | "">(filter.value.minSizeOnDisk ?? "");
const age = ref<Age | "">(ageOf(filter.value));

const active = computed(() => [category, minSize, age].some((field) => field.value !== ""));

watch([category, minSize, age], () => {
  const next: Filter = {};
  if (category.value) next.category = category.value;
  if (minSize.value) next.minSizeOnDisk = minSize.value;
  if (age.value) {
    const { days, newer } = ages[age.value];
    next[newer ? "modifiedAfter" : "modifiedBefore"] = Date.now() - days * DAY_MS;
  }
  filter.value = next;
});

function clear() {
  category.value = "";
  minSize.value = "";
  age.value = "";
}
</script>

<template>
  <div class="filters">
    <label v-if="files">
      {{ t("filter.type") }}
      <select v-model="category" name="category">
        <option value="">{{ t("filter.any") }}</option>
        <option v-for="name in categories" :key="name" :value="name">
          {{ t(`category.${name}`) }}
        </option>
      </select>
    </label>
    <label>
      {{ t("filter.size") }}
      <select v-model="minSize" name="size">
        <option value="">{{ t("filter.any") }}</option>
        <option v-for="size in sizes" :key="size" :value="size">
          {{ t("filter.atLeast", { size: formatSize(size) }) }}
        </option>
      </select>
    </label>
    <label v-if="files">
      {{ t("filter.date") }}
      <select v-model="age" name="age">
        <option value="">{{ t("filter.any") }}</option>
        <option v-for="name in ageNames" :key="name" :value="name">
          {{ t(`filter.${name}`) }}
        </option>
      </select>
    </label>
    <button v-if="active" type="button" class="quiet" @click="clear">
      {{ t("filter.clear") }}
    </button>
  </div>
</template>
