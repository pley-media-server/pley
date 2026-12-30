import { Route, Routes } from "react-router";
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { encodeId } from "@/lib/ids";
import { apiError, LocationDisplay, mockApi, renderWithProviders } from "@/test/render";
import { WatchTogetherPage } from "./WatchTogetherPage";

function open(route: string, join: () => unknown = () => ({ code: "K7QWX2MP", item_id: 7 })) {
  const requests = mockApi({ "POST /api/rooms/K7QWX2MP/join": join });
  renderWithProviders(
    <Routes>
      <Route path="/watch-together/:code?" element={<WatchTogetherPage />} />
      <Route path="*" element={<LocationDisplay />} />
    </Routes>,
    { route },
  );
  return requests;
}
const player = `/play/${encodeId(7)}?room=K7QWX2MP`;

describe("WatchTogetherPage", () => {
  it("opens the player from a room's link", async () => {
    open("/watch-together/K7QWX2MP");
    expect(await screen.findByTestId("location")).toHaveTextContent(player);
  });

  it("takes a code typed in lowercase, or a whole link", async () => {
    open("/watch-together");
    const field = screen.getByLabelText("Room code");
    await userEvent.type(field, "k7qw");
    expect(screen.getByRole("button", { name: "Join" })).toBeDisabled();
    await userEvent.clear(field);
    await userEvent.click(field);
    await userEvent.paste("https://pley.example/watch-together/k7qwx2mp");
    expect(field).toHaveValue("K7QW-X2MP");
    await userEvent.click(screen.getByRole("button", { name: "Join" }));
    expect(await screen.findByTestId("location")).toHaveTextContent(player);
  });

  it("says why it can't, and lets another code be typed", async () => {
    open("/watch-together/K7QWX2MP", () => apiError(404, "not_found", "no such room"));
    expect(await screen.findByRole("alert")).toHaveTextContent("There's no such room, or you can't watch its title on this server.");
    await userEvent.type(screen.getByLabelText("Room code"), "{Backspace}");
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
  });
});
