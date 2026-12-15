import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { OPACITY, useFloatingAppearance } from "./floatingAppearance";

beforeEach(() => {
  window.localStorage.clear();
  document.documentElement.removeAttribute("data-material");
  document.documentElement.style.removeProperty("--float-alpha");
  // Windows refuses the frosted backdrop: only the transparent material can still show through.
  vi.mocked(invoke).mockResolvedValue(false);
});
afterEach(cleanup);

describe("floating window material", () => {
  it("keeps one opacity per material and stores them apart", () => {
    const { result } = renderHook(() => useFloatingAppearance());
    expect(result.current.material).toBe("translucent");
    expect(result.current.opacity).toBe(OPACITY.translucent.initial);
    act(() => result.current.setMaterial("clear"));
    expect(result.current.opacity).toBe(OPACITY.clear.initial);
    act(() => result.current.setOpacity(10));
    expect(window.localStorage.getItem(OPACITY.clear.key)).toBe("10");
    expect(window.localStorage.getItem(OPACITY.translucent.key)).toBeNull();
    act(() => result.current.setMaterial("translucent"));
    expect(result.current.opacity).toBe(OPACITY.translucent.initial);
  });

  it("ignores a stored opacity outside the range of its material", () => {
    window.localStorage.setItem("vozvi.floating.material", "clear");
    window.localStorage.setItem(OPACITY.clear.key, "3");
    expect(renderHook(() => useFloatingAppearance()).result.current.opacity).toBe(OPACITY.clear.initial);
  });

  it("paints the transparent background without help from Windows, and the legible toggle goes solid", async () => {
    window.localStorage.setItem("vozvi.floating.material", "clear");
    window.localStorage.setItem(OPACITY.clear.key, "10");
    const { result } = renderHook(() => useFloatingAppearance(true));
    await waitFor(() => expect(document.documentElement.dataset.material).toBe("clear"));
    expect(document.documentElement.style.getPropertyValue("--float-alpha")).toBe("10");
    act(() => result.current.toggleLegible());
    expect(document.documentElement.dataset.material).toBe("solid");
    expect(document.documentElement.style.getPropertyValue("--float-alpha")).toBe("100");
    // The override is temporary: nothing is stored.
    expect(window.localStorage.getItem("vozvi.floating.material")).toBe("clear");
    expect(window.localStorage.getItem(OPACITY.clear.key)).toBe("10");
  });

  it("draws frosted glass solid when Windows does not provide it", async () => {
    const { result } = renderHook(() => useFloatingAppearance(true));
    await waitFor(() => expect(result.current.refused).toBe(true));
    expect(document.documentElement.dataset.material).toBe("solid");
    expect(document.documentElement.style.getPropertyValue("--float-alpha")).toBe("100");
  });
});
