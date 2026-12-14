import { useCallback, useEffect, useState } from "react";

/** Texto lembrado em `localStorage[key]`. Sem storage, vale só enquanto o componente existir. */
export function useStored(key: string, initial = ""): [string, (v: string) => void] {
  const read = useCallback(() => {
    try { return localStorage.getItem(key) ?? initial; } catch { return initial; }
  }, [key, initial]);
  const [value, setValue] = useState(read);
  useEffect(() => setValue(read()), [read]);
  const set = useCallback((v: string) => {
    setValue(v);
    try {
      if (v === initial) localStorage.removeItem(key);
      else localStorage.setItem(key, v);
    } catch { /* sem storage: só nesta sessão */ }
  }, [key, initial]);
  return [value, set];
}
