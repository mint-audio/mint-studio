import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HOLD_MS, HoldButton } from "@mint-studio/ui";

beforeEach(() => vi.useFakeTimers());
afterEach(() => vi.useRealTimers());

function setup(required: boolean) {
  const onConfirm = vi.fn();
  const onCancel = vi.fn();
  render(<HoldButton required={required} onConfirm={onConfirm} onCancel={onCancel}>Eject deck A</HoldButton>);
  return { onConfirm, onCancel, button: screen.getByRole("button", { name: "Eject deck A" }) };
}

describe("HoldButton", () => {
  it("acts on a plain press when no hold is required", () => {
    const { onConfirm, button } = setup(false);
    fireEvent.click(button);
    expect(onConfirm).toHaveBeenCalledTimes(1);
    expect(button).not.toHaveAttribute("aria-description");
  });

  it("ignores a press and acts after an 800 ms pointer hold", () => {
    const { onConfirm, onCancel, button } = setup(true);
    expect(button).toHaveAttribute("aria-description", "Hold to confirm");
    fireEvent.click(button);
    expect(onConfirm).not.toHaveBeenCalled();
    fireEvent.pointerDown(button, { button: 0, pointerId: 1 });
    expect(button).toHaveAttribute("data-holding");
    act(() => vi.advanceTimersByTime(HOLD_MS - 1));
    expect(onConfirm).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(1));
    expect(onConfirm).toHaveBeenCalledTimes(1);
    fireEvent.pointerUp(button);
    expect(onCancel).not.toHaveBeenCalled();
  });

  it("cancels when released or left early, and says so", () => {
    const { onConfirm, onCancel, button } = setup(true);
    fireEvent.pointerDown(button, { button: 0, pointerId: 1 });
    act(() => vi.advanceTimersByTime(400));
    fireEvent.pointerLeave(button);
    act(() => vi.advanceTimersByTime(800));
    expect(onConfirm).not.toHaveBeenCalled();
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(button).not.toHaveAttribute("data-holding");
  });

  it("holds with Space or Enter on the focused control; key repeat does not restart it", () => {
    const { onConfirm, onCancel, button } = setup(true);
    fireEvent.keyDown(button, { code: "Space", key: " " });
    act(() => vi.advanceTimersByTime(300));
    fireEvent.keyDown(button, { code: "Space", key: " ", repeat: true });
    act(() => vi.advanceTimersByTime(500));
    expect(onConfirm).toHaveBeenCalledTimes(1);
    fireEvent.keyDown(button, { code: "Enter", key: "Enter" });
    fireEvent.keyUp(button, { code: "Enter", key: "Enter" });
    expect(onCancel).toHaveBeenCalledTimes(1);
    expect(onConfirm).toHaveBeenCalledTimes(1);
  });
});
