import { fireEvent, render, screen } from "@testing-library/react";
import { expect, test } from "vitest";
import { SignIn } from "./SignIn";

test("shows why signing in failed", async () => {
  const tried: string[][] = [];
  render(
    <SignIn
      onSignIn={async (email, password) => {
        tried.push([email, password]);
        return "Invalid login credentials";
      }}
    />,
  );
  fireEvent.change(screen.getByLabelText("Email"), { target: { value: "me@example.com" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "nope" } });
  fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
  expect((await screen.findByRole("alert")).textContent).toBe("Invalid login credentials");
  expect(tried).toEqual([["me@example.com", "nope"]]);
});
