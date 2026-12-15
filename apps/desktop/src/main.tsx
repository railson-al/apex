import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { ApiProvider, tauriApi } from "./lib/api";
import { restoreTheme } from "./lib/theme";
import "@fontsource-variable/inter";
import "./styles.css";

restoreTheme();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ApiProvider api={tauriApi}>
      <App />
    </ApiProvider>
  </StrictMode>,
);
