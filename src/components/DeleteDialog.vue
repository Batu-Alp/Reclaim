<script setup lang="ts">
import { computed, onMounted, ref, shallowRef } from "vue";
import {
  cancelScan,
  openWindowsSetting,
  prepareDeletion,
  startDeletion,
  type DeletionProgress,
  type DeletionResult,
  type LeftReason,
  type Review,
} from "../api";
import { formatNumber, formatSize, t } from "../i18n";

const props = defineProps<{ scanId: number; ids: number[] }>();
/** `changed` is true if anything may have been moved. */
const emit = defineEmits<{ close: [changed: boolean]; error: [error: unknown] }>();

const dialog = ref<HTMLDialogElement>();
const review = shallowRef<Review>();
const progress = shallowRef<DeletionProgress>();
const result = shallowRef<DeletionResult>();
const started = ref(false);
const stopping = ref(false);

const movable = computed(() => review.value?.items.filter((item) => !item.blocked) ?? []);
const blocked = computed(() => review.value?.items.filter((item) => item.blocked) ?? []);
const hasUnknown = computed(() => movable.value.some((item) => !item.rule));
const canMove = computed(() => movable.value.length > 0 && review.value?.bin === "ready");
const isMoving = computed(() => progress.value !== undefined && result.value === undefined);

onMounted(async () => {
  dialog.value!.showModal();
  try {
    review.value = await prepareDeletion(props.scanId, props.ids);
  } catch (error) {
    fail(error);
  }
});

function fail(error: unknown) {
  emit("error", error);
  progress.value = undefined;
  dialog.value?.close();
}

async function move() {
  if (!canMove.value || progress.value) return;
  started.value = true;
  progress.value = { done: 0, total: movable.value.length };
  try {
    result.value = await startDeletion(review.value!.planId, (now) => (progress.value = now));
  } catch (error) {
    fail(error);
  }
}

function onClose() {
  // The browser only lets a page refuse the first Escape. The result has to stay
  // on screen, so the dialog comes back while items are being moved.
  if (isMoving.value) dialog.value?.showModal();
  else emit("close", started.value);
}

function stop() {
  stopping.value = true;
  cancelScan().catch((error) => emit("error", error));
}

function openBin() {
  openWindowsSetting("recycleBin").catch((error) => emit("error", error));
}

const leftText = (reason: LeftReason) =>
  reason.kind === "os" ? t("left.os", { code: reason.code }) : t(`left.${reason.kind}`);
</script>

<template>
  <dialog
    ref="dialog"
    class="wide"
    aria-labelledby="delete-title"
    @cancel="isMoving && $event.preventDefault()"
    @close="onClose"
  >
    <div class="dialog-body">
      <template v-if="result">
        <h2 id="delete-title">
          {{ t(result.movedCount > 0 ? "delete.done" : "delete.nothingMoved") }}
        </h2>
        <dl class="totals">
          <div>
            <dt>{{ t("delete.moved") }}</dt>
            <dd>{{ formatSize(result.movedBytes) }}</dd>
          </div>
          <div>
            <dt>{{ t("delete.freed") }}</dt>
            <dd>{{ formatSize(0) }}</dd>
          </div>
        </dl>
        <p v-if="result.movedCount > 0">
          {{ t("delete.emptyLater", { size: formatSize(result.toFree) }) }}
        </p>
        <template v-if="result.left.length > 0">
          <h3>{{ t("delete.left", { count: formatNumber(result.left.length) }) }}</h3>
          <ul class="items">
            <li v-for="item in result.left" :key="item.path">
              <span class="path" :title="item.path">{{ item.path }}</span>
              <span class="reason">{{ leftText(item.reason) }}</span>
            </li>
          </ul>
        </template>
        <p v-if="result.movedCount > 0" class="muted">{{ t("delete.rescan") }}</p>
        <div class="actions">
          <button v-if="result.movedCount > 0" type="button" @click="openBin">
            {{ t("setting.recycleBin") }}
          </button>
          <button type="button" class="primary" @click="dialog!.close()">
            {{ t("settings.close") }}
          </button>
        </div>
      </template>

      <template v-else-if="progress">
        <h2 id="delete-title">{{ t("delete.moving") }}</h2>
        <progress :value="progress.done" :max="progress.total"></progress>
        <p role="status">
          {{
            t("delete.progress", {
              done: formatNumber(progress.done),
              total: formatNumber(progress.total),
            })
          }}
        </p>
        <div class="actions">
          <button type="button" :disabled="stopping" @click="stop">
            {{ t(stopping ? "delete.stopping" : "delete.stop") }}
          </button>
        </div>
      </template>

      <template v-else>
        <h2 id="delete-title">{{ t("delete.title") }}</h2>
        <p v-if="!review" role="status">{{ t("delete.preparing") }}</p>
        <template v-else>
          <dl class="totals">
            <div>
              <dt>{{ t("delete.toMove", { count: formatNumber(movable.length) }) }}</dt>
              <dd>{{ formatSize(review.bytes) }}</dd>
            </div>
            <div>
              <dt>{{ t("delete.willFree") }}</dt>
              <dd>{{ formatSize(review.toFree) }}</dd>
            </div>
          </dl>
          <p v-if="movable.length > 0 && review.bin !== 'ready'" class="warning">
            {{ t(review.bin === "missing" ? "delete.noBin" : "delete.binTooSmall") }}
          </p>
          <p v-else-if="hasUnknown" class="warning">{{ t("delete.unknown") }}</p>
          <ul v-if="movable.length > 0" class="items">
            <li v-for="item in movable" :key="item.id">
              <span class="path" :title="item.path">{{ item.path }}</span>
              <span class="muted">
                {{
                  item.rule
                    ? t(`rule.${item.rule}.title`)
                    : t(item.isFolder ? "delete.folder" : "delete.file")
                }}
              </span>
              <span class="item-size">{{ formatSize(item.bytes) }}</span>
            </li>
          </ul>
          <template v-if="blocked.length > 0">
            <h3>{{ t("delete.willStay", { count: formatNumber(blocked.length) }) }}</h3>
            <ul class="items">
              <li v-for="item in blocked" :key="item.id">
                <span class="path" :title="item.path">{{ item.path }}</span>
                <span class="reason">{{ t(`blocked.${item.blocked!}`) }}</span>
              </li>
            </ul>
          </template>
          <p class="muted">{{ t("delete.explain") }}</p>
        </template>
        <div class="actions">
          <button type="button" autofocus @click="dialog!.close()">{{ t("delete.cancel") }}</button>
          <button type="button" class="danger" :disabled="!canMove" @click="move">
            {{ t("delete.confirm") }}
          </button>
        </div>
      </template>
    </div>
  </dialog>
</template>
