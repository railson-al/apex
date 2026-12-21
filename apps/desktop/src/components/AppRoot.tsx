import { createContext, useContext } from "react";

/** The `.fx.app` element. Dialogs, the model picker and the toast render inside it, positioned against it. */
const Ctx = createContext<HTMLElement | null>(null);
export const AppRootProvider = Ctx.Provider;
export const useAppRoot = (): HTMLElement => useContext(Ctx) ?? document.body;
