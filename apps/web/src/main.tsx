import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "./index.css";
import { installGlobalErrorHooks } from "@/lib/telemetry";
import App from "./App";

installGlobalErrorHooks();

const rootEl = document.getElementById("root");
if (rootEl) {
  createRoot(rootEl).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}
