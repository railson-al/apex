import { act, render, screen, waitFor } from "@testing-library/react";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M } from "../../lib/protocol";
import { ConnectionBanner } from "../common/ConnectionBanner";
import { AgentsStatus } from "../sidebar/AgentsStatus";

describe("reconexão com o daemon", () => {
  it("mostra a faixa só enquanto desconectado com erro", () => {
    const m = mockApi({});
    render(<ApiProvider api={m.api}><ConnectionBanner /></ApiProvider>);
    expect(screen.queryByRole("status")).toBeNull();
    act(() => m.setConnection({ connected: false, error: "asafd fechou a conexão" }));
    expect(screen.getByRole("status")).toHaveTextContent("Reconectando ao asafd… asafd fechou a conexão");
    act(() => m.setConnection({ connected: true, error: null }));
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("não mostra a faixa na inicialização antes da 1ª conexão", () => {
    const m = mockApi({});
    m.setConnection({ connected: false, error: null });
    render(<ApiProvider api={m.api}><ConnectionBanner /></ApiProvider>);
    expect(screen.queryByRole("status")).toBeNull();
  });

  it("recarrega os dados ao reconectar", async () => {
    let n = 0;
    const m = mockApi({ [M.AGENT_STATUS]: () => { n++; return []; } });
    render(<ApiProvider api={m.api}><AgentsStatus /></ApiProvider>);
    await waitFor(() => expect(n).toBe(1));
    act(() => m.setConnection({ connected: true, error: null }));
    expect(n).toBe(1); // já estava conectado: sem reload
    act(() => m.setConnection({ connected: false, error: "caiu" }));
    act(() => m.setConnection({ connected: true, error: null }));
    await waitFor(() => expect(n).toBe(2));
  });
});
