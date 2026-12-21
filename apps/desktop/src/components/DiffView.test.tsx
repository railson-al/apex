import { fireEvent, render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { DiffLine } from "../types";
import { DiffView, VIRTUAL_ABOVE } from "./DiffView";

const lines = (n: number): DiffLine[] => Array.from({ length: n }, (_, i) => ({ kind: i % 3 === 0 ? "added" : "context", text: `line ${i}` }));
const rows = (el: HTMLElement) => [...el.querySelectorAll(".diff-row")];

describe("DiffView", () => {
  it("renders a short diff whole, with signs and kinds", () => {
    const { container } = render(<DiffView lines={[{ kind: "removed", text: "old" }, { kind: "added", text: "new" }, { kind: "hunk", text: "@@ -1 +1 @@" }]} />);
    const r = rows(container);
    expect(r).toHaveLength(3);
    expect(r[0]?.className).toContain("removed");
    expect(r[0]?.textContent).toBe("-old");
    expect(r[1]?.textContent).toBe("+new");
    expect(container.querySelector(".virtual")).toBeNull();
  });

  it("draws only the rows in view for a long diff, and moves the window on scroll", () => {
    const { container } = render(<DiffView lines={lines(5000)} maxHeight={400} />);
    const box = container.querySelector(".diff") as HTMLElement;
    const first = rows(container);
    expect(first.length).toBeLessThan(60);
    expect(first[0]?.textContent).toContain("line 0");
    expect((box.firstElementChild as HTMLElement).style.height).toBe(`${5000 * 20.4}px`);

    box.scrollTop = 20.4 * 3000;
    fireEvent.scroll(box);
    const after = rows(container);
    expect(after.length).toBeLessThan(60);
    expect(after.some((r) => r.textContent?.includes("line 3000"))).toBe(true);
    expect(after.some((r) => r.textContent?.endsWith("line 0"))).toBe(false);
  });

  it("switches to virtual mode just above the threshold", () => {
    expect(render(<DiffView lines={lines(VIRTUAL_ABOVE)} />).container.querySelector(".virtual")).toBeNull();
    expect(render(<DiffView lines={lines(VIRTUAL_ABOVE + 1)} />).container.querySelector(".virtual")).not.toBeNull();
  });

  it("says when the engine cut the diff", () => {
    const { getByText } = render(<DiffView lines={lines(3)} truncated />);
    expect(getByText("Mudança longa demais, mostrando só o começo.")).toBeTruthy();
  });
});
