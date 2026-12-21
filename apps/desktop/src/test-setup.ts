import { cleanup } from "@testing-library/react";
import { afterEach, beforeEach } from "vitest";
import { setLanguage } from "./i18n";

// The prototype's copy is Portuguese, so the tests read it in Portuguese unless they pick another language.
beforeEach(() => setLanguage("pt-BR"));
afterEach(() => {
  cleanup();
  document.body.innerHTML = "";
});
