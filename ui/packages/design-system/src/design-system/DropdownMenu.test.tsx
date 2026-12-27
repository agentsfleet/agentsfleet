import { describe, it, expect } from "vitest";
import { render, screen } from "@testing-library/react";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
} from "./DropdownMenu";

const UPPERCASE = "uppercase";

describe("DropdownMenu", () => {
  it("an inset label takes the same indent an inset item adds", () => {
    render(
      <DropdownMenu open>
        <DropdownMenuContent>
          <DropdownMenuLabel inset data-testid="label">Workspace</DropdownMenuLabel>
          <DropdownMenuItem inset>Rename</DropdownMenuItem>
          <DropdownMenuItem>Delete</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>,
    );
    const [insetItem, plainItem] = screen.getAllByRole("menuitem");
    const indent = [...(insetItem?.classList ?? [])].filter((cls) => !plainItem?.classList.contains(cls));
    expect(indent).not.toEqual([]);
    expect([...screen.getByTestId("label").classList]).toEqual(expect.arrayContaining(indent));
  });

  it("keeps section labels and proper names in sentence case", () => {
    render(
      <DropdownMenu open>
        <DropdownMenuContent>
          <DropdownMenuLabel data-testid="default">Workspace</DropdownMenuLabel>
          <DropdownMenuLabel data-testid="name" variant="name">
            John&apos;s account
          </DropdownMenuLabel>
        </DropdownMenuContent>
      </DropdownMenu>,
    );
    expect(screen.getByTestId("default").className.split(" ")).not.toContain(UPPERCASE);
    expect(screen.getByTestId("name").className.split(" ")).not.toContain(UPPERCASE);
  });
});
