import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource-variable/inter";
import "./styles.css"; // antes do App: o CSS de cada tela vem depois e vence empates
import App from "./App";
import { ApiProvider, tauriApi } from "./lib/api";
import { applyPrefs } from "./lib/prefs";
import { restoreTheme } from "./lib/theme";

restoreTheme();
applyPrefs();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <ApiProvider api={tauriApi}>
      <App />
    </ApiProvider>
  </StrictMode>,
);
