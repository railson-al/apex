import { useState } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Menu } from "../common/Menu";
import { Modal } from "../common/Modal";
import { isToggleLeftKey } from "../../App";

const opts = ["a", "b", "c", "d"].map((v) => ({ value: v, label: v.toUpperCase() }));

function Harness({ search = false, onChange = () => {} }: { search?: boolean; onChange?: (v: string) => void }) {
  return (
    <>
      <Menu
        label="Modelo" value="b" options={opts} onChange={onChange} trigger="Modelo"
        search={search ? { placeholder: "Buscar", onSubmit: () => {} } : undefined}
      />
      <button>depois</button>
    </>
  );
}

describe("Menu", () => {
  it("Esc e escolha devolvem o foco ao gatilho", async () => {
    const onChange = vi.fn();
    render(<Harness onChange={onChange} />);
    const trigger = screen.getByRole("button", { name: "Modelo" });
    await userEvent.click(trigger);
    expect(screen.getByRole("menuitemradio", { name: "B" })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(trigger).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    await userEvent.keyboard("{ArrowDown}{Enter}");
    expect(onChange).toHaveBeenCalledWith("c");
    expect(trigger).toHaveFocus();
  });

  it("Tab sai pelas bordas fechando o menu; só um item na ordem do Tab", async () => {
    render(<Harness />);
    await userEvent.click(screen.getByRole("button", { name: "Modelo" }));
    const tabbable = screen.getAllByRole("menuitemradio").filter((el) => el.tabIndex === 0);
    expect(tabbable.map((el) => el.textContent)).toEqual(["B"]);
    await userEvent.tab();
    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.getByRole("button", { name: "Modelo" })).toHaveFocus();
  });

  it("setas a partir da busca: ↑ vai ao último, ↑ no primeiro volta à busca", async () => {
    render(<Harness search />);
    await userEvent.click(screen.getByRole("button", { name: "Modelo" }));
    const input = screen.getByRole("textbox", { name: "Buscar" });
    expect(input).toHaveFocus();
    await userEvent.keyboard("{ArrowUp}");
    expect(screen.getByRole("menuitemradio", { name: "D" })).toHaveFocus();
    await userEvent.keyboard("{Home}");
    expect(screen.getByRole("menuitemradio", { name: "A" })).toHaveFocus();
    await userEvent.keyboard("{ArrowUp}");
    expect(input).toHaveFocus();
    await userEvent.keyboard("{End}");
    expect(screen.getByRole("menuitemradio", { name: "D" })).toHaveFocus();
  });
});

function ModalHarness() {
  const [open, setOpen] = useState(false);
  const [n, setN] = useState(0);
  return (
    <>
      <button onClick={() => setOpen(true)}>abrir</button>
      {open && (
        <Modal title="Diálogo" onClose={() => setOpen(false)}>
          <input aria-label="nome" onChange={() => setN(n + 1)} />
          <button>ok</button>
        </Modal>
      )}
    </>
  );
}

describe("Modal", () => {
  it("prende o Tab, mantém o foco ao re-renderizar e devolve ao gatilho", async () => {
    render(<ModalHarness />);
    const opener = screen.getByRole("button", { name: "abrir" });
    await userEvent.click(opener);
    const input = screen.getByRole("textbox", { name: "nome" });
    await userEvent.click(input);
    await userEvent.type(input, "abc"); // re-render do pai com onClose novo
    expect(input).toHaveFocus();
    await userEvent.tab();
    expect(screen.getByRole("button", { name: "ok" })).toHaveFocus();
    await userEvent.tab();
    expect(input).toHaveFocus();
    await userEvent.tab({ shift: true });
    expect(screen.getByRole("button", { name: "ok" })).toHaveFocus();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(opener).toHaveFocus();
  });

  it("arrastar seleção para fora não fecha; clique no fundo fecha", async () => {
    render(<ModalHarness />);
    await userEvent.click(screen.getByRole("button", { name: "abrir" }));
    const dialog = screen.getByRole("dialog");
    const backdrop = dialog.parentElement!;
    fireEvent.mouseDown(screen.getByRole("textbox", { name: "nome" }));
    fireEvent.click(backdrop);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    fireEvent.mouseDown(backdrop);
    fireEvent.click(backdrop);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("Esc num menu dentro do diálogo fecha só o menu", async () => {
    render(<Modal title="D" onClose={() => { throw new Error("não devia fechar"); }}><Harness /></Modal>);
    await userEvent.click(screen.getByRole("button", { name: "Modelo" }));
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});

describe("Ctrl+B", () => {
  it("usa a tecla física B", () => {
    const k = { ctrlKey: true, shiftKey: false, altKey: false, metaKey: false };
    expect(isToggleLeftKey({ ...k, code: "KeyB" })).toBe(true);
    expect(isToggleLeftKey({ ...k, code: "KeyN" })).toBe(false); // ex.: "b" em outro layout cai noutra tecla
    expect(isToggleLeftKey({ ...k, shiftKey: true, code: "KeyB" })).toBe(false);
  });
});
