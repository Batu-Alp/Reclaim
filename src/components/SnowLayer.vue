<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, watch } from "vue";
import { useSnowPause } from "../snow";

interface Flake {
  /** Share of the window width and height, so resizing keeps the snow even. */
  x: number;
  y: number;
  radius: number;
  /** Pixels per second. */
  speed: number;
  sway: number;
}

const FRAME_MS = 1000 / 30;
const MAX_FLAKES = 110;
const PIXELS_PER_FLAKE = 9_000;

const canvas = ref<HTMLCanvasElement>();
const pause = useSnowPause();
const flakes: Flake[] = Array.from({ length: MAX_FLAKES }, () => {
  const near = Math.random();
  return {
    x: Math.random(),
    y: Math.random(),
    radius: 1 + near * 2,
    speed: 14 + near * 26,
    sway: Math.random() * 2 * Math.PI,
  };
});

let frame = 0;
let last = 0;

function step(now: number) {
  frame = requestAnimationFrame(step);
  const elapsed = now - last;
  if (elapsed < FRAME_MS - 2) return;
  last = now;
  // After a pause the snow goes on where it was.
  draw(Math.min(elapsed, 100) / 1000);
}

function draw(seconds: number) {
  const element = canvas.value;
  const context = element?.getContext("2d");
  if (!element || !context) return;
  const { innerWidth: width, innerHeight: height, devicePixelRatio: scale } = window;
  const pixels = [Math.round(width * scale), Math.round(height * scale)] as const;
  if (element.width !== pixels[0] || element.height !== pixels[1]) {
    [element.width, element.height] = pixels;
  }
  context.setTransform(scale, 0, 0, scale, 0, 0);
  context.clearRect(0, 0, width, height);
  context.fillStyle = getComputedStyle(element).color;
  context.beginPath();
  for (const flake of flakes.slice(0, (width * height) / PIXELS_PER_FLAKE)) {
    flake.y += (flake.speed * seconds) / height;
    flake.sway += seconds * 0.7;
    if (flake.y * height > height + flake.radius) {
      flake.y = -flake.radius / height;
      flake.x = Math.random();
    }
    const x = flake.x * width + Math.sin(flake.sway) * 10;
    const y = flake.y * height;
    context.moveTo(x + flake.radius, y);
    context.arc(x, y, flake.radius, 0, 2 * Math.PI);
  }
  context.fill();
}

onMounted(() => {
  watch(
    pause,
    (reason) => {
      cancelAnimationFrame(frame);
      if (!reason) frame = requestAnimationFrame(step);
      // Half-fallen snow would look like dirt on the screen.
      else canvas.value?.getContext("2d")?.reset();
    },
    { immediate: true },
  );
});
onBeforeUnmount(() => cancelAnimationFrame(frame));
</script>

<template>
  <canvas ref="canvas" class="snow" aria-hidden="true"></canvas>
</template>
