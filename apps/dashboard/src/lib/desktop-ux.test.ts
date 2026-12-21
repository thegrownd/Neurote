import { describe, expect, it } from "vitest";
import { ApiRequestError } from "./api";
import { makeThreadTitle, MAX_CHAT_THREADS, normalizeThreads } from "./chat-storage";
import {
  DesktopAgentStatusSchema,
  LocalChatHistoryStoreSchema,
} from "./desktop-api";
import { toFriendlyError } from "./friendly-errors";
import { MODEL_PRESET_CATALOG } from "./presets";

describe("v1.2.2 Friendly Indonesian Error Mapper & Active Presets", () => {
  it("translates technical gateway error codes while preserving real upstream details", () => {
    const authErr = toFriendlyError(
      new ApiRequestError({
        status: 401,
        code: "UNAUTHORIZED",
        message: "Upstream rejected key",
        requestId: "req_123",
      }),
    );
    expect(authErr.title).toContain("Ditolak");
    expect(authErr.message).toContain("Upstream rejected key");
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
    expect(rateErr.message).toContain("Too many requests");

    const routingErr = toFriendlyError(
      new ApiRequestError({
        status: 503,
        code: "ROUTING_FAILED",
        message: "No eligible candidate",
      }),
    );
    expect(routingErr.suggestion).toContain("Pasang AI");
  });

  it("distinguishes upstream Gemini model retirement from local unregistered models", () => {
    const retiredErr = toFriendlyError(
      new ApiRequestError({
        status: 404,
        code: "MODEL_NOT_FOUND",
        message:
          "This model models/gemini-2.5-flash is no longer available to new users. Please update your code to use models/gemini-3.5-flash-lite.",
        requestId: "req_gem_404",
      }),
    );
    expect(retiredErr.title).toBe("Model Tidak Tersedia di Penyedia AI");
    expect(retiredErr.message).toContain("gemini-3.5-flash-lite");
    expect(retiredErr.suggestion).toContain("Cari Model Lain");

    const localMissing = toFriendlyError(
      new ApiRequestError({
        status: 404,
        code: "MODEL_NOT_FOUND",
        message: "Model 'unknown-model' was not found.",
      }),
    );
    expect(localMissing.title).toBe("Model AI Belum Terpasang");
    expect(localMissing.message).toContain("unknown-model");
  });

  it("recognizes provider billing / insufficient balance errors clearly", () => {
    const balanceErr = toFriendlyError(
      new ApiRequestError({
        status: 403,
        code: "FORBIDDEN",
        message:
          "Upstream provider 'openai_compatible' billing/balance error (HTTP 402): Insufficient Balance",
      }),
    );
    expect(balanceErr.title).toContain("Saldo");
    expect(balanceErr.message).toContain("Insufficient Balance");
  });

  it("recommends current active Gemini models ahead of legacy 2.5 models", () => {
    const geminiPresets = MODEL_PRESET_CATALOG.filter(
      (m) => m.provider_hint === "gemini",
    );
    const defaultTop3 = geminiPresets.slice(0, 3).map((m) => m.model_identifier);
    expect(defaultTop3).toContain("gemini-3.5-flash-lite");
    expect(defaultTop3).toContain("gemini-flash-latest");
    expect(defaultTop3).not.toContain("gemini-2.5-flash");
  });

  it("handles local network fetch failures warmly", () => {
    const netErr = toFriendlyError(new TypeError("Failed to fetch"));
    expect(netErr.title).toContain("Tidak Terjangkau");
  });

  it("normalizes persistent multi-thread chat history and validates v1.3.0 desktop schemas", () => {
    expect(makeThreadTitle("   ")).toBe("Percakapan Baru");
    expect(
      makeThreadTitle("Cek spek laptop saya dan jalankan terminal untuk folder ini"),
    ).toMatch(/\.\.\.$/);

    const many = Array.from({ length: 65 }, (_, i) => ({
      id: `chat-${i}`,
      title: "",
      turns: [
        { id: `u-${i}`, role: "user", content: `Pesan ke-${i}` },
        {
          id: `a-${i}`,
          role: "assistant",
          content: "Siap!",
          usedUniversalProtocol: true,
        },
        { bad: true },
      ],
    }));
    const normalized = normalizeThreads([...many, null, { invalid: true }]);
    expect(normalized).toHaveLength(MAX_CHAT_THREADS);
    expect(normalized[0].title).toBe("Pesan ke-0");
    expect(normalized[0].turns).toHaveLength(2);
    expect(normalized[0].turns[1].usedUniversalProtocol).toBe(true);

    const status = DesktopAgentStatusSchema.parse({
      available: true,
      workspace_root: "C:\\Users\\Demo\\Documents",
      approval_mode: "auto-read-only",
      os: "windows",
      shell: "PowerShell",
      shortcuts: [{ label: "Documents", path: "C:\\Users\\Demo\\Documents" }],
      skills: [
        {
          name: "run_command",
          label: "Terminal",
          description: "Jalankan perintah terminal",
          requires_approval_by_default: true,
        },
      ],
    });
    expect(status.skills[0].name).toBe("run_command");

    const store = LocalChatHistoryStoreSchema.parse({
      version: 1,
      save_history: true,
      active_thread_id: "chat-0",
      threads: normalized.slice(0, 1),
    });
    expect(store.threads).toHaveLength(1);

    const maxStepsErr = toFriendlyError(
      new ApiRequestError({
        status: 500,
        code: "MAX_STEPS_EXCEEDED",
        message: "Agen mencapai batas maksimum 15 langkah tool.",
      }),
    );
    expect(maxStepsErr.title).toContain("Batas Langkah");
  });
});
