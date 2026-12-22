import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: { ignored: ["**/src-tauri/**", "**/target/**", "**/crates/**"] },
  },
  // Keeps light-dark() as it is. The rewritten form ignores a color-scheme set
  // on a single element, which the theme previews rely on.
  build: { target: "es2022", cssTarget: "chrome123" },
  test: { environment: "happy-dom", include: ["tests/**/*.test.ts"] },
});
