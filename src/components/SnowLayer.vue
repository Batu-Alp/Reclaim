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
  angle: number;
  /** Radians per second. */
  spin: number;
  /** Far flakes are small, slow and faint. */
  opacity: number;
  shape: Path2D;
}

/** Branches of one arm: distance from the centre and length, as shares of the radius. */
type Branches = [at: number, length: number][];

const SMALL_SHAPES: Branches[] = [[[0.55, 0.38]]];
const LARGE_SHAPES: Branches[] = [
  [[0.35, 0.24], [0.62, 0.32]],
  [[0.3, 0.3], [0.54, 0.24], [0.76, 0.16]],
  [[0.5, 0.42], [0.76, 0.2]],
];
/** Below this radius several branches blur into a dot. */
const LARGE_RADIUS = 7;
const FRAME_MS = 1000 / 30;
const MAX_FLAKES = 90;
const PIXELS_PER_FLAKE = 13_000;

const canvas = ref<HTMLCanvasElement>();
const pause = useSnowPause();
const flakes: Flake[] = Array.from({ length: MAX_FLAKES }, () => {
  // Squared, so that most flakes are far away.
  const near = Math.random() ** 2;
  const radius = 5 + near * 7;
  const shapes = radius < LARGE_RADIUS ? SMALL_SHAPES : LARGE_SHAPES;
  return {
    x: Math.random(),
    y: Math.random(),
    radius,
    speed: 16 + near * 26,
    sway: Math.random() * 2 * Math.PI,
    angle: Math.random() * 2 * Math.PI,
    spin: (Math.random() - 0.5) * 0.8,
    opacity: 0.55 + near * 0.45,
    shape: crystal(radius, shapes[Math.floor(Math.random() * shapes.length)]!),
  };
});

/** Six equal arms, each with pairs of branches that point outwards. */
function crystal(radius: number, branches: Branches): Path2D {
  const path = new Path2D();
  for (let arm = 0; arm < 6; arm++) {
    const angle = (arm * Math.PI) / 3;
    const tipX = Math.cos(angle) * radius;
    const tipY = Math.sin(angle) * radius;
    path.moveTo(0, 0);
    path.lineTo(tipX, tipY);
    for (const [at, length] of branches) {
      for (const side of [angle - Math.PI / 3, angle + Math.PI / 3]) {
        path.moveTo(tipX * at, tipY * at);
        path.lineTo(
          tipX * at + Math.cos(side) * radius * length,
          tipY * at + Math.sin(side) * radius * length,
        );
      }
    }
  }
  return path;
}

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
  context.strokeStyle = getComputedStyle(element).color;
  context.lineCap = "round";
  for (const flake of flakes.slice(0, (width * height) / PIXELS_PER_FLAKE)) {
    flake.y += (flake.speed * seconds) / height;
    flake.sway += seconds * 0.7;
    flake.angle += flake.spin * seconds;
    if (flake.y * height > height + flake.radius) {
      flake.y = -flake.radius / height;
      flake.x = Math.random();
    }
    const x = flake.x * width + Math.sin(flake.sway) * 10;
    const y = flake.y * height;
    const cos = Math.cos(flake.angle) * scale;
    const sin = Math.sin(flake.angle) * scale;
    context.setTransform(cos, sin, -sin, cos, x * scale, y * scale);
    context.globalAlpha = flake.opacity;
    context.lineWidth = 0.7 + flake.radius * 0.05;
    context.stroke(flake.shape);
  }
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
