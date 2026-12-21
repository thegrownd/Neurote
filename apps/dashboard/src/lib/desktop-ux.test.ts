import { describe, expect, it } from "vitest";
import { ApiRequestError } from "./api";
import { toFriendlyError } from "./friendly-errors";

describe("v1.2.0 Friendly Indonesian Error Mapper", () => {
  it("translates technical gateway error codes into clear everyday Indonesian guidance", () => {
    const authErr = toFriendlyError(
      new ApiRequestError({
        status: 401,
        code: "UNAUTHORIZED",
        message: "Upstream rejected key",
        requestId: "req_123",
      }),
    );
    expect(authErr.title).toContain("Ditolak");
    expect(authErr.suggestion).toBeTruthy();
    expect(authErr.technicalCode).toBe("UNAUTHORIZED");
    expect(authErr.requestId).toBe("req_123");

    const rateErr = toFriendlyError(
      new ApiRequestError({
        status: 429,
        code: "RATE_LIMITED",
        message: "Too many requests",
      }),
    );
    expect(rateErr.title).toContain("Terlalu Banyak");

    const routingErr = toFriendlyError(
      new ApiRequestError({
        status: 503,
        code: "ROUTING_FAILED",
        message: "No eligible candidate",
      }),
    );
    expect(routingErr.suggestion).toContain("Pasang AI");
  });

  it("handles local network fetch failures warmly", () => {
    const netErr = toFriendlyError(new TypeError("Failed to fetch"));
    expect(netErr.title).toContain("Tidak Terjangkau");
  });
});
