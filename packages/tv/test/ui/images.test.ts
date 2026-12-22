import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, type Api } from "../../src/api/client";
import { ImageLoader } from "../../src/ui/images";

/** A loader whose pictures come at once, or answer 404 where `gone`. */
function loader(gone = false) {
  const send = vi.fn(() => (gone ? Promise.reject(new ApiError(404, "not_found", "gone")) : Promise.resolve({ body: new Blob(["x"]) })));
  return { images: new ImageLoader({ url: (p: string) => p, send } as unknown as Api), send };
}

const settled = () => new Promise((r) => setTimeout(r, 0));

describe("a picture fetched ahead", () => {
  const before = URL.createObjectURL;
  beforeEach(() => {
    URL.createObjectURL = () => "blob:x";
  });
  afterEach(() => {
    URL.createObjectURL = before;
  });

  it("is there when it is shown", async () => {
    const { images, send } = loader();
    images.prefetch("/a");
    await settled();
    expect(images.ready("/a")).toBe("blob:x");
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("isn't fetched again once loaded", async () => {
    const { images, send } = loader();
    images.prefetch("/a");
    await settled();
    images.prefetch("/a");
    await settled();
    expect(images.ready("/a")).toBe("blob:x");
    expect(send).toHaveBeenCalledTimes(1);
  });

  it("isn't asked for again when there is none", async () => {
    const { images, send } = loader(true);
    images.prefetch("/a");
    await settled();
    expect(images.isMissing("/a")).toBe(true);
    images.prefetch("/a");
    await settled();
    expect(send).toHaveBeenCalledTimes(1);
  });
});
