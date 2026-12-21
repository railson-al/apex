import { describe, expect, it } from "vitest";
import { canResume, isWorking } from "./threadState";
import type { Note, Status } from "./types";

const of = (status: Status, note: Note) => ({ status, note });

describe("thread state", () => {
  it("working means running or waiting for a slot", () => {
    expect(isWorking(of("running", { type: "starting" }))).toBe(true);
    expect(isWorking(of("queued", { type: "in_queue", position: 2 }))).toBe(true);
    expect(isWorking(of("needs_you", { type: "answered" }))).toBe(false);
    expect(isWorking(of("failed", { type: "failed", message: "x" }))).toBe(false);
  });

  it("resumes what failed, was interrupted, was stopped by the user or ran out of review rounds", () => {
    expect(canResume(of("failed", { type: "failed", message: "x" }))).toBe(true);
    for (const type of ["interrupted", "stopped_by_user"] as const) expect(canResume(of("needs_you", { type }))).toBe(true);
    expect(canResume(of("needs_you", { type: "too_many_rounds", rounds: 3 }))).toBe(true);
    expect(canResume(of("needs_you", { type: "answered" }))).toBe(false);
    expect(canResume(of("needs_you", { type: "plan_ready" }))).toBe(false);
  });
});
