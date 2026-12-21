import { describe, expect, it } from "vitest";
import {
  buildIntegrationSnippets,
  lookupModelPreset,
  MODEL_PRESET_CATALOG,
  PROVIDER_PRESETS,
} from "./presets";
import { parseRulesToVisual, serializeVisualToRules } from "./routing-rules";

describe("v1.1.0 Soft-Code Presets & Integration Snippets", () => {
  it("provides presets for all major providers without embedded secrets", () => {
    const ids = PROVIDER_PRESETS.map((p) => p.id);
    expect(ids).toContain("openai");
    expect(ids).toContain("anthropic");
    expect(ids).toContain("gemini");
    expect(ids).toContain("groq");
    expect(ids).toContain("deepseek");
    expect(ids).toContain("ollama");

    for (const preset of PROVIDER_PRESETS) {
      expect(preset.base_url).toMatch(/^https?:\/\//);
      expect(preset.slug).toMatch(/^[a-z0-9_-]+$/);
    }
  });

  it("matches curated model catalog presets case-insensitively", () => {
    expect(MODEL_PRESET_CATALOG.length).toBeGreaterThan(8);
    const gpt = lookupModelPreset("GPT-4O-MINI");
    expect(gpt?.display_name).toBe("GPT-4o Mini");
    expect(gpt?.capabilities.streaming).toBe("supported");
    expect(lookupModelPreset("non-existent-model-xyz")).toBeUndefined();
  });

  it("generates ready-to-paste OpenAI-compatible SDK snippets with normalized /v1 base URL", () => {
    const res = buildIntegrationSnippets({
      baseUrl: "http://127.0.0.1:8080/",
      apiKey: "nrk_demo_123",
      model: "gpt-4o-mini",
      policyName: "hemat-biaya",
    });

    expect(res.v1BaseUrl).toBe("http://127.0.0.1:8080/v1");
    expect(res.env).toContain("OPENAI_BASE_URL=http://127.0.0.1:8080/v1");
    expect(res.env).toContain("OPENAI_API_KEY=nrk_demo_123");
    expect(res.javascript).toContain("X-Neuroute-Policy");
    expect(res.python).toContain("hemat-biaya");
    expect(res.curl).toContain("Authorization: Bearer nrk_demo_123");
  });
});

describe("v1.1.0 Visual Routing Rule Builder lossless round-trip", () => {
  it("round-trips priority, weights, restrictions, explicit fallbacks, and passthrough rules", () => {
    const initialRules = [
      {
        priority: 10,
        rule_type: "provider_priority",
        conditions: {},
        actions: { providers: ["openai", "anthropic"] },
        enabled: true,
      },
      {
        priority: 20,
        rule_type: "provider_weight",
        conditions: {},
        actions: { weights: { openai: 70, anthropic: 30 } },
        enabled: true,
      },
      {
        priority: 30,
        rule_type: "provider_restriction",
        conditions: {},
        actions: {
          allowed_providers: ["openai", "anthropic"],
          excluded_providers: ["legacy-slow"],
        },
        enabled: true,
      },
      {
        priority: 40,
        rule_type: "fallback_models",
        conditions: { model: "gpt-4o" },
        actions: { fallback_models: ["claude-sonnet-4-20250514", "gemini-2.5-flash"] },
        enabled: true,
      },
      {
        priority: 99,
        rule_type: "provider_priority",
        conditions: {},
        actions: { providers: ["disabled-rule"] },
        enabled: false,
      },
    ];

    const visual = parseRulesToVisual(initialRules);
    expect(visual.providerPriority).toEqual(["openai", "anthropic"]);
    expect(visual.providerWeights).toEqual([
      { providerSlug: "openai", weight: 70 },
      { providerSlug: "anthropic", weight: 30 },
    ]);
    expect(visual.allowedProviders).toEqual(["openai", "anthropic"]);
    expect(visual.excludedProviders).toEqual(["legacy-slow"]);
    expect(visual.fallbackChains).toEqual([
      {
        sourceModel: "gpt-4o",
        fallbackModels: ["claude-sonnet-4-20250514", "gemini-2.5-flash"],
      },
    ]);
    expect(visual.passthroughRules).toHaveLength(1);

    const serialized = serializeVisualToRules(visual);
    expect(serialized).toHaveLength(5);
    expect(parseRulesToVisual(serialized)).toEqual(visual);
  });
});
