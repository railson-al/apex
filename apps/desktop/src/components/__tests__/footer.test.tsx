import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, type AgentUpdate } from "../../lib/protocol";
import { formatBytes } from "../../lib/appMemory";
import { Footer } from "../footer/Footer";

const upd = (agent: string, installed: string | null, latest: string | null, available = false, extra: Partial<AgentUpdate> = {}): AgentUpdate => ({
  agent: agent as AgentUpdate["agent"], installed_version: installed, latest_version: latest,
  install_method: installed ? "npm" : null, update_available: available,
  update_command: installed ? `npm install -g ${agent}@latest` : null, self_update: false, can_run: false, error: null, ...extra,
});

describe("Footer", () => {
  it("mostra RAM e a atualização disponível", async () => {
    const params: unknown[] = [];
    const m = mockApi({
      [M.AGENT_UPDATES]: (p) => {
        params.push(p);
        return [
          upd("claude", "2.0.1", "2.0.5", true, { install_method: "native", update_command: "claude update", self_update: true }),
          upd("codex", "0.46.0", "0.46.0"),
          upd("gemini", null, null),
          upd("opencode", "1.0.0", "1.1.0", true, { install_method: "nix", update_command: null }),
        ];
      },
    });
    render(<ApiProvider api={m.api}><Footer readMemory={async () => 300 * 1024 ** 2} /></ApiProvider>);
    expect(await screen.findByText("RAM 300 MB")).toBeInTheDocument();
    expect(await screen.findByText("2 atualizações de CLI")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: /Atualizações das CLIs/ }));
    expect(screen.getByText("não instalada")).toBeInTheDocument();
    expect(screen.getByText("0.46.0 · atual")).toBeInTheDocument();
    expect(screen.getByText("instalador nativo")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "copiar “claude update”" })).toBeInTheDocument();
    expect(screen.getByText("atualize manualmente")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "verificar agora" }));
    await waitFor(() => expect(params).toEqual([null, { force: true }]));
  });

  it("sem atualizações e fora do Tauri", async () => {
    const m = mockApi({ [M.AGENT_UPDATES]: () => [upd("claude", "2.0.5", "2.0.5")] });
    render(<ApiProvider api={m.api}><Footer readMemory={async () => null} /></ApiProvider>);
    expect(await screen.findByText("CLIs atualizadas")).toBeInTheDocument();
    expect(screen.queryByText(/RAM/)).toBeNull();
  });

  it("formata bytes", () => {
    expect(formatBytes(512 * 1024 ** 2)).toBe("512 MB");
    expect(formatBytes(1.5 * 1024 ** 3)).toBe("1.50 GB");
  });
});

describe("Footer · Atualizar", () => {
  it("roda a atualização e mostra o resultado vindo do daemon", async () => {
    const m = mockApi({
      [M.AGENT_UPDATES]: () => [upd("claude", "2.0.1", "2.0.5", true, { install_method: "native", update_command: "claude update", self_update: true, can_run: true })],
      [M.AGENT_UPDATE_RUN]: () => ({ started: true }),
    });
    render(<ApiProvider api={m.api}><Footer readMemory={async () => null} /></ApiProvider>);
    await userEvent.click(await screen.findByRole("button", { name: /Atualizações das CLIs/ }));
    await userEvent.click(screen.getByRole("button", { name: "Atualizar" }));
    expect(m.calls.find((c) => c.method === M.AGENT_UPDATE_RUN)?.params).toEqual({ agent: "claude" });
    expect(screen.getByText("atualizando…")).toBeInTheDocument();
    expect(screen.getByText("Atualizando claude…")).toBeInTheDocument();

    act(() => m.emit({ method: M.EV_AGENT_UPDATE, params: {
      agent: "claude", state: "done", output: "ok",
      update: upd("claude", "2.0.5", "2.0.5", false, { install_method: "native", update_command: "claude update", self_update: true, can_run: true }),
    } }));
    expect(await screen.findByText("Atualizado para 2.0.5.")).toBeInTheDocument();
    expect(screen.getByText("2.0.5 · atual")).toBeInTheDocument();
    expect(screen.getByText("CLIs atualizadas")).toBeInTheDocument();
  });

  it("mostra a saída quando a atualização falha e só oferece copiar quando não pode rodar", async () => {
    const m = mockApi({
      [M.AGENT_UPDATES]: () => [
        upd("codex", "0.1.0", "0.2.0", true, { can_run: true }),
        upd("claude", "2.0.1", "2.0.5", true, { install_method: "winget", update_command: "winget upgrade Anthropic.ClaudeCode", can_run: false }),
      ],
      [M.AGENT_UPDATE_RUN]: () => ({ started: true }),
    });
    render(<ApiProvider api={m.api}><Footer readMemory={async () => null} /></ApiProvider>);
    await userEvent.click(await screen.findByRole("button", { name: /Atualizações das CLIs/ }));
    expect(screen.getAllByRole("button", { name: "Atualizar" })).toHaveLength(1);
    expect(screen.getByRole("button", { name: "copiar comando" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Atualizar" }));
    act(() => m.emit({ method: M.EV_AGENT_UPDATE, params: { agent: "codex", state: "error", output: "EACCES: permission denied", update: null } }));
    expect(await screen.findByText("Falha ao atualizar")).toBeInTheDocument();
    expect(screen.getByText("EACCES: permission denied")).toBeInTheDocument();
  });
});
