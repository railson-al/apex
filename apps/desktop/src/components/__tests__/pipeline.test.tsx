import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { ApiProvider } from "../../lib/api";
import { mockApi } from "../../test/mockApi";
import { M, type Settings } from "../../lib/protocol";
import { SettingsDialog } from "../common/SettingsDialog";
import { resetModelCache } from "../threads/RunOptionsBar";

const loaded: Settings = {
  default_agent: "claude",
  theme: "dark",
  worktree_root: "/wt",
  pipeline: {
    max_concurrent: 2,
    max_review_attempts: 4,
    stages: {
      research: { agent: "codex", model: "gpt-5.5", permission_mode: "plan", effort: null },
      planning: { model: "claude-opus-5-5", effort: "high" },
    },
  },
};

function openSettings(settings: Settings = loaded) {
  resetModelCache();
  localStorage.clear();
  const m = mockApi({
    [M.SETTINGS_GET]: () => settings,
    [M.SETTINGS_SET]: (p) => p,
  });
  render(<ApiProvider api={m.api}><SettingsDialog onClose={() => {}} /></ApiProvider>);
  return m;
}

/** Abre o seletor de modelo da etapa, troca para a aba da assinatura e escolhe o modelo padrão dela. */
async function pickAgent(user: ReturnType<typeof userEvent.setup>, stage: string, agent: string) {
  await user.click(await screen.findByRole("button", { name: `Modelo da etapa ${stage}` }));
  await user.click(screen.getByRole("tab", { name: agent }));
  await user.click(screen.getByRole("menuitemradio", { name: /^(Modelo padrão|Herdar agente e modelo)$/ }));
}

describe("SettingsDialog — Pipeline de Tasks", () => {
  it("salvar preserva o pipeline carregado e envia max_concurrent alterado", async () => {
    const m = openSettings();
    const user = userEvent.setup();
    const max = await screen.findByLabelText("Execuções simultâneas");
    expect(max).toHaveValue(2);

    await user.clear(max);
    await user.type(max, "3");
    await user.click(screen.getByRole("button", { name: "Salvar" }));

    await waitFor(() => expect(m.calls.some((c) => c.method === M.SETTINGS_SET)).toBe(true));
    const sent = m.calls.find((c) => c.method === M.SETTINGS_SET)!.params as Settings;
    expect(sent.pipeline).toEqual({
      max_concurrent: 3,
      max_review_attempts: 4,
      stages: {
        research: { agent: "codex", model: "gpt-5.5", permission_mode: "plan" },
        planning: { model: "claude-opus-5-5", effort: "high" },
      },
    });
    expect(sent.default_agent).toBe("claude");
    expect(sent.theme).toBe("dark");
    expect(sent.worktree_root).toBe("/wt");
  });

  it("mostra os padrões de modo por etapa e bloqueia valor inválido", async () => {
    openSettings({ ...loaded, pipeline: { ...loaded.pipeline, stages: {} } });
    const user = userEvent.setup();
    expect(await screen.findByRole("option", { name: "Padrão (auto)" })).toBeInTheDocument();
    expect(screen.getAllByRole("option", { name: "Padrão (plan)" })).toHaveLength(3);

    const max = screen.getByLabelText("Execuções simultâneas");
    await user.clear(max);
    await user.type(max, "0");
    expect(screen.getByRole("button", { name: "Salvar" })).toBeDisabled();
    expect(screen.getByRole("alert")).toHaveTextContent("Execuções simultâneas");
  });

  it("trocar o agente de uma etapa limpa o modelo que pertencia ao agente anterior", async () => {
    const m = openSettings();
    const user = userEvent.setup();
    await pickAgent(user, "Planejamento", "Codex");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(m.calls.some((c) => c.method === M.SETTINGS_SET)).toBe(true));
    const sent = m.calls.find((c) => c.method === M.SETTINGS_SET)!.params as Settings;
    expect(sent.pipeline.stages.planning).toEqual({ agent: "codex" });
  });
  it("escolhe modelo e esforço de outra assinatura pelas abas do seletor", async () => {
    const m = openSettings();
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Modelo da etapa Planejamento" }));
    await user.click(screen.getByRole("tab", { name: "Gemini" }));
    await user.click(screen.getByRole("menuitemradio", { name: "gemini-2.5-pro" }));
    await user.click(screen.getByRole("button", { name: "Modelo da etapa Planejamento" }));
    await user.click(screen.getByRole("tab", { name: "Claude" }));
    await user.click(screen.getByRole("menuitemradio", { name: "Sonnet 5.5" }));
    await user.click(screen.getByRole("button", { name: "Modelo da etapa Planejamento" }));
    await user.click(screen.getByRole("radio", { name: "Alto" }));
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(m.calls.some((c) => c.method === M.SETTINGS_SET)).toBe(true));
    const sent = m.calls.find((c) => c.method === M.SETTINGS_SET)!.params as Settings;
    expect(sent.pipeline.stages.planning).toEqual({ model: "claude-sonnet-5-5", effort: "high" });
  });
});
