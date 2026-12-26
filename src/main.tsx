import React, { Suspense, lazy } from "react";
import { createRoot } from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App, { LoadingSkeleton } from "./App";
import "./styles.css";

// v0.12: the main window statically imports App (no lazy round-trip
// before first paint — it is the primary surface); only the floating
// mini window stays lazy, and its Suspense fallback reuses the app
// loading skeleton instead of bare text.
const FloatingApp = lazy(() => import("./FloatingApp"));

let label = "main";
try {
  label = getCurrentWindow().label;
} catch {
  label = "main";
}

createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    {label === "floating" ? (
      <Suspense fallback={<LoadingSkeleton />}>
        <FloatingApp />
      </Suspense>
    ) : (
      <App />
    )}
  </React.StrictMode>,
);
