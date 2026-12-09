import { openExternalUrl } from "../openExternalUrl";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn().mockResolvedValue(undefined) }));

afterEach(() => {
  delete (window as any).__TAURI_INTERNALS__;
  vi.restoreAllMocks();
});

it("abre o PR pelo comando nativo no desktop", async () => {
  (window as any).__TAURI_INTERNALS__ = {};
  const { invoke } = await import("@tauri-apps/api/core");
  const url = "https://github.com/acme/app/pull/42";
  await openExternalUrl(url);
  expect(invoke).toHaveBeenCalledWith("open_external_url", { url });
});

it("no navegador usa uma nova aba sem acesso ao opener", async () => {
  const open = vi.spyOn(window, "open").mockReturnValue(null);
  await openExternalUrl("https://github.com/acme/app/pull/42");
  expect(open).toHaveBeenCalledWith("https://github.com/acme/app/pull/42", "_blank", "noopener,noreferrer");
});

it("recusa protocolos de execução em links recebidos", async () => {
  const open = vi.spyOn(window, "open").mockReturnValue(null);
  for (const url of ["javascript:alert(1)", "file:///etc/passwd", "data:text/html,x", "não é uma url"]) {
    await expect(openExternalUrl(url)).rejects.toThrow();
  }
  expect(open).not.toHaveBeenCalled();
});
