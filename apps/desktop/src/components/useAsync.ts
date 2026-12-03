import { useCallback, useEffect, useRef, useState } from "react";
import { useOptionalApi } from "../lib/api";

/**
 * Carrega dados com reload manual. Respostas fora de ordem são descartadas
 * (só a requisição mais recente pode escrever o estado) e `data` é zerado
 * quando as dependências mudam.
 */
export function useAsync<T>(fn: () => Promise<T>, deps: unknown[]) {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const seq = useRef(0);
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const run = useCallback(fn, deps);
  const reload = useCallback(async () => {
    const my = ++seq.current;
    setLoading(true);
    try {
      const v = await run();
      if (my === seq.current) {
        setData(v);
        setError(null);
      }
    } catch (e) {
      if (my === seq.current) setError(String(e));
    } finally {
      if (my === seq.current) setLoading(false);
    }
  }, [run]);
  useEffect(() => {
    setData(null);
    void reload();
    return () => {
      seq.current++; // invalida requisições em voo
    };
  }, [reload]);
  // Ao reconectar com o daemon, recarrega: notificações da queda foram perdidas.
  const api = useOptionalApi();
  const wasDown = useRef(false);
  useEffect(() => {
    if (!api) return;
    return api.onConnection((s) => {
      if (!s.connected) wasDown.current = true;
      else if (wasDown.current) {
        wasDown.current = false;
        void reload();
      }
    });
  }, [api, reload]);
  return { data, error, loading, reload, setData };
}

/** Props para tornar um elemento não-botão clicável acessível por teclado. */
export function pressable(onPress: () => void) {
  return {
    role: "button" as const,
    tabIndex: 0,
    onClick: onPress,
    onKeyDown: (e: { key: string; preventDefault: () => void; target: unknown; currentTarget: unknown }) => {
      if ((e.key === "Enter" || e.key === " ") && e.target === e.currentTarget) {
        e.preventDefault();
        onPress();
      }
    },
  };
}
