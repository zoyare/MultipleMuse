import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    target: "es2022",
    // Stage 12: WebView2 is evergreen Chromium — no modulepreload
    // polyfill needed; explicit no-sourcemap keeps the bundle lean.
    modulePreload: { polyfill: false },
    sourcemap: false,
    reportCompressedSize: false,
    // Stage 7: stable vendor chunk (React) is parsed once and cached by
    // WebView2; per-window code splits via React.lazy in main.tsx.
    rollupOptions: {
      output: { manualChunks: { vendor: ["react", "react-dom", "react-dom/client", "scheduler"] } },
    },
  },
  test: { environment: "node", include: ["src/**/*.test.{ts,tsx}"] },
});
