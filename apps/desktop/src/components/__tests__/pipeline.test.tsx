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
    await user.selectOptions(await screen.findByLabelText("Agente da etapa Planejamento"), "codex");
    expect(screen.getByLabelText("Modelo da etapa Planejamento")).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Salvar" }));
    await waitFor(() => expect(m.calls.some((c) => c.method === M.SETTINGS_SET)).toBe(true));
    const sent = m.calls.find((c) => c.method === M.SETTINGS_SET)!.params as Settings;
    expect(sent.pipeline.stages.planning).toEqual({ agent: "codex" });
  });
});
