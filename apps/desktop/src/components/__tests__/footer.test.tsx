import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, type AgentUpdate } from "../../lib/protocol";
import { formatBytes } from "../../lib/appMemory";
import { Footer } from "../footer/Footer";

const upd = (agent: string, installed: string | null, latest: string | null, available = false, extra: Partial<AgentUpdate> = {}): AgentUpdate => ({
  agent: agent as AgentUpdate["agent"], installed_version: installed, latest_version: latest,
  install_method: installed ? "npm" : null, update_available: available,
  update_command: installed ? `npm install -g ${agent}@latest` : null, self_update: false, error: null, ...extra,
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
