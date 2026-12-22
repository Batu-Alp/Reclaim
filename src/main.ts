import { createApp } from "vue";
import App from "./App.vue";
import { initSettings } from "./settings";
import "./styles.css";

// Lets the UI run in a normal browser with fake data during development.
if (import.meta.env.DEV && !("__TAURI_INTERNALS__" in window)) {
  const { installMock } = await import("./dev/mock");
  installMock();
}

// Before the first render, so the app never flashes in the wrong language or
// theme. It still has to start if the settings cannot be read.
await initSettings().catch(console.error);

createApp(App).mount("#app");
