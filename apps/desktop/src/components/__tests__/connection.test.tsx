import { act, render, screen, waitFor } from "@testing-library/react";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, PROTOCOL_VERSION } from "../../lib/protocol";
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

describe("versão do daemon", () => {
  it("avisa quando o asafd conectado é de outra versão do protocolo", async () => {
    const m = mockApi({ [M.PING]: () => ({ pong: true, protocol: 1 }) });
    render(<ApiProvider api={m.api}><ConnectionBanner /></ApiProvider>);
    expect(await screen.findByRole("alert")).toHaveTextContent("asafd desatualizado");
    expect(screen.getByRole("alert")).toHaveTextContent(`protocolo 1, o app espera ${PROTOCOL_VERSION}`);
  });

  it("não avisa com a versão certa", async () => {
    const m = mockApi({ [M.PING]: () => ({ pong: true, protocol: PROTOCOL_VERSION }) });
    render(<ApiProvider api={m.api}><ConnectionBanner /></ApiProvider>);
    await waitFor(() => expect(m.calls.some((c) => c.method === M.PING)).toBe(true));
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
