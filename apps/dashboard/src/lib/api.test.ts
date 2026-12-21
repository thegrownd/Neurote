import { describe, expect, it, vi } from "vitest";
import { z } from "zod";
import {
  apiRequest,
  getCsrfToken,
  setCsrfToken,
} from "./api";
import {
  CreateApiKeyFormSchema,
  CreateProviderFormSchema,
  LoginFormSchema,
  LoginResponseSchema,
  RegisterModelFormSchema,
  RoutingPolicyFormSchema,
} from "./schemas";

describe("NEUROUTE Dashboard Security & API Client", () => {
  it("sends credentials: include on all requests and attaches X-CSRF-Token only on mutations", async () => {
    setCsrfToken("csrf-secret-token-123");
    expect(getCsrfToken()).toBe("csrf-secret-token-123");

    const calls: Array<{ url: string; init?: RequestInit }> = [];
    const mockFetch: typeof fetch = vi.fn(async (input, init) => {
      calls.push({ url: String(input), init });
      return new Response(JSON.stringify({ ok: true }), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    });

    await apiRequest("/api/admin/providers", z.object({ ok: z.boolean() }), {
      method: "GET",
      fetchImpl: mockFetch,
    });
    await apiRequest("/api/admin/api-keys", z.object({ ok: z.boolean() }), {
      method: "POST",
      body: { name: "svc" },
      fetchImpl: mockFetch,
    });

    expect(calls).toHaveLength(2);
    expect(calls[0].init?.credentials).toBe("include");
    const getHeaders = calls[0].init?.headers as Record<string, string>;
    expect(getHeaders["X-CSRF-Token"]).toBeUndefined();

    expect(calls[1].init?.credentials).toBe("include");
    const postHeaders = calls[1].init?.headers as Record<string, string>;
    expect(postHeaders["X-CSRF-Token"]).toBe("csrf-secret-token-123");

    setCsrfToken(null);
  });

  it("parses standard NEUROUTE error envelopes including 429 RATE_LIMITED and retry-after", async () => {
    const mockFetch: typeof fetch = vi.fn(async () => {
      return new Response(
        JSON.stringify({
          error: {
            code: "RATE_LIMITED",
            message: "Too many login attempts.",
            request_id: "req_rl_01",
            details: null,
          },
        }),
        {
          status: 429,
          headers: {
            "content-type": "application/json",
            "retry-after": "45",
          },
        },
      );
    });

    await expect(
      apiRequest("/api/auth/login", z.object({}), {
        method: "POST",
        body: { email: "a@b.test", password: "bad" },
        fetchImpl: mockFetch,
      }),
    ).rejects.toMatchObject({
      status: 429,
      code: "RATE_LIMITED",
      requestId: "req_rl_01",
      retryAfterSecs: 45,
    });
  });

  it("strips raw session_token from LoginResponseSchema so browser relies exclusively on HttpOnly cookie", () => {
    const parsed = LoginResponseSchema.parse({
      session_id: "11111111-1111-4111-8111-111111111111",
      session_token: "nrs_must_be_stripped_by_zod",
      csrf_token: "csrf_abc",
      expires_at: "2026-12-22T00:00:00Z",
      role: "system_admin",
      active_organization_id: null,
      user: {
        id: "22222222-2222-4222-8222-222222222222",
        email: "admin@neuroute.local",
        display_name: "Admin",
        status: "active",
        is_system_admin: true,
      },
    });
    expect("session_token" in parsed).toBe(false);
    expect(parsed.csrf_token).toBe("csrf_abc");
  });
});

describe("Zod Form Validation Schemas", () => {
  it("validates login, provider, model, routing policy, and api key forms strictly", () => {
    expect(
      LoginFormSchema.safeParse({ email: "not-an-email", password: "abc" })
        .success,
    ).toBe(false);
    expect(
      LoginFormSchema.safeParse({ email: "admin@acme.test", password: "pw" })
        .success,
    ).toBe(true);

    expect(
      CreateProviderFormSchema.safeParse({
        name: "OpenAI",
        slug: "BAD SLUG!!",
        provider_type: "openai",
        timeout_ms: 30000,
        status: "active",
      }).success,
    ).toBe(false);

    expect(
      RegisterModelFormSchema.safeParse({
        provider_id: "11111111-1111-4111-8111-111111111111",
        model_identifier: "gpt-4o-mini",
        display_name: "GPT-4o Mini",
        status: "enabled",
        streaming: "unknown",
        tool_calling: "unknown",
        structured_output: "unknown",
        image_input: "unknown",
        currency: "USD",
        input_price_per_million: "0.15",
        output_price_per_million: "0.60",
      }).success,
    ).toBe(true);

    expect(
      RoutingPolicyFormSchema.safeParse({
        name: "bad-json",
        strategy: "lowest_cost",
        fallback_enabled: false,
        status: "active",
        rules_json: "{not valid array",
      }).success,
    ).toBe(false);

    expect(
      CreateApiKeyFormSchema.safeParse({
        name: "svc-key",
        scope_chat: true,
        scope_models: true,
        rpm_limit: "0",
      }).success,
    ).toBe(false);
  });
});
