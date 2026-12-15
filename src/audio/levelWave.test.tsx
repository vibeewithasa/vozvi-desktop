import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LevelWave, appendLevel } from "./levelWave";

afterEach(cleanup);

describe("level line", () => {
  it("keeps the latest 48 readings and counts a missing reading as silence", () => {
    const many = Array.from({ length: 60 }, (_, index) => index / 100);
    const next = appendLevel(many, null);
    expect(next).toHaveLength(48);
    expect(next[next.length - 1]).toBe(0);
    expect(next[0]).toBe(many[13]);
  });

  it("rests flat when nothing is captured, whatever readings it was given", () => {
    const { container } = render(<LevelWave levels={[1, 1, 1]} live={false} />);
    const heights = [...container.querySelectorAll("i")].map((bar) => (bar as HTMLElement).style.height);
    expect(heights).toHaveLength(48);
    expect(new Set(heights)).toEqual(new Set(["3%"]));
  });

  it("draws only the reported peak while live", () => {
    const { container } = render(<LevelWave levels={[0, 0.25, 1]} live />);
    const heights = [...container.querySelectorAll("i")].map((bar) => (bar as HTMLElement).style.height);
    expect(heights.slice(45)).toEqual(["3%", "50%", "100%"]);
    expect(heights[0]).toBe("3%");
  });
});
