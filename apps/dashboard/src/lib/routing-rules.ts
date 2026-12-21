import type { RoutingPolicyRulePayload } from "./api";

export interface ProviderWeightItem {
  providerSlug: string;
  weight: number;
}

export interface FallbackChainItem {
  sourceModel: string;
  fallbackModels: string[];
}

export interface VisualRoutingRules {
  providerPriority: string[];
  providerWeights: ProviderWeightItem[];
  allowedProviders: string[];
  excludedProviders: string[];
  fallbackChains: FallbackChainItem[];
  passthroughRules: RoutingPolicyRulePayload[];
}

export function emptyVisualRules(): VisualRoutingRules {
  return {
    providerPriority: [],
    providerWeights: [],
    allowedProviders: [],
    excludedProviders: [],
    fallbackChains: [],
    passthroughRules: [],
  };
}

function asStringArray(value: unknown): string[] {
  if (!Array.isArray(value)) return [];
  return value
    .filter((v): v is string => typeof v === "string")
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

/**
 * Parses backend `RoutingPolicyRulePayload[]` into structured visual editor state
 * while preserving unrecognized custom rules cleanly for lossless round-trips.
 */
export function parseRulesToVisual(
  rules: RoutingPolicyRulePayload[],
): VisualRoutingRules {
  const result = emptyVisualRules();

  for (const rule of rules) {
    if (!rule.enabled) {
      result.passthroughRules.push(rule);
      continue;
    }

    const type = rule.rule_type.trim().toLowerCase();
    const actions = rule.actions ?? {};
    const conditions = rule.conditions ?? {};

    if (type === "provider_priority") {
      const slugs = asStringArray(actions.providers ?? actions.provider_slugs);
      if (slugs.length > 0) {
        result.providerPriority = slugs;
        continue;
      }
      if (typeof actions.provider === "string" && actions.provider.trim()) {
        if (!result.providerPriority.includes(actions.provider.trim())) {
          result.providerPriority.push(actions.provider.trim());
        }
        continue;
      }
    }

    if (type === "provider_weight") {
      const weightsObj = actions.weights;
      if (weightsObj && typeof weightsObj === "object" && !Array.isArray(weightsObj)) {
        for (const [slug, val] of Object.entries(weightsObj as Record<string, unknown>)) {
          const num = Number(val);
          if (slug.trim() && Number.isFinite(num) && num > 0) {
            result.providerWeights.push({
              providerSlug: slug.trim(),
              weight: Math.round(num),
            });
          }
        }
        continue;
      }
      if (typeof actions.provider === "string" && actions.provider.trim()) {
        const num = Number(actions.weight ?? 1);
        result.providerWeights.push({
          providerSlug: actions.provider.trim(),
          weight: Number.isFinite(num) && num > 0 ? Math.round(num) : 1,
        });
        continue;
      }
    }

    if (type === "provider_restriction") {
      const allowed = asStringArray(actions.allowed_providers ?? actions.allow);
      const excluded = asStringArray(actions.excluded_providers ?? actions.deny);
      if (allowed.length > 0 || excluded.length > 0) {
        for (const s of allowed) {
          if (!result.allowedProviders.includes(s)) result.allowedProviders.push(s);
        }
        for (const s of excluded) {
          if (!result.excludedProviders.includes(s)) result.excludedProviders.push(s);
        }
        continue;
      }
    }

    if (type === "fallback_models") {
      const sourceModel =
        typeof conditions.model === "string" && conditions.model.trim()
          ? conditions.model.trim()
          : "*";
      const fallbacks = asStringArray(
        actions.fallback_models ?? actions.models ?? actions.fallbacks,
      );
      if (fallbacks.length > 0) {
        result.fallbackChains.push({
          sourceModel,
          fallbackModels: fallbacks,
        });
        continue;
      }
    }

    result.passthroughRules.push(rule);
  }

  return result;
}

/**
 * Serializes visual rule builder state into canonical backend `RoutingPolicyRulePayload[]`
 * compatible with `neuroute-router` deterministic evaluation (`FR-ROUTE-001`..`FR-ROUTE-007`).
 */
export function serializeVisualToRules(
  visual: VisualRoutingRules,
): RoutingPolicyRulePayload[] {
  const rules: RoutingPolicyRulePayload[] = [];
  let priority = 10;

  if (visual.providerPriority.length > 0) {
    rules.push({
      priority,
      rule_type: "provider_priority",
      conditions: {},
      actions: { providers: visual.providerPriority },
      enabled: true,
    });
    priority += 10;
  }

  const validWeights = visual.providerWeights.filter(
    (w) => w.providerSlug.trim().length > 0 && w.weight > 0,
  );
  if (validWeights.length > 0) {
    const weightsRecord: Record<string, number> = {};
    for (const item of validWeights) {
      weightsRecord[item.providerSlug] = Math.max(1, Math.round(item.weight));
    }
    rules.push({
      priority,
      rule_type: "provider_weight",
      conditions: {},
      actions: { weights: weightsRecord },
      enabled: true,
    });
    priority += 10;
  }

  if (visual.allowedProviders.length > 0 || visual.excludedProviders.length > 0) {
    const actions: Record<string, unknown> = {};
    if (visual.allowedProviders.length > 0) {
      actions.allowed_providers = visual.allowedProviders;
    }
    if (visual.excludedProviders.length > 0) {
      actions.excluded_providers = visual.excludedProviders;
    }
    rules.push({
      priority,
      rule_type: "provider_restriction",
      conditions: {},
      actions,
      enabled: true,
    });
    priority += 10;
  }

  for (const chain of visual.fallbackChains) {
    const cleaned = chain.fallbackModels
      .map((m) => m.trim())
      .filter((m) => m.length > 0);
    if (cleaned.length === 0) continue;
    const conditions: Record<string, unknown> =
      chain.sourceModel && chain.sourceModel !== "*"
        ? { model: chain.sourceModel }
        : {};
    rules.push({
      priority,
      rule_type: "fallback_models",
      conditions,
      actions: { fallback_models: cleaned },
      enabled: true,
    });
    priority += 10;
  }

  for (const extra of visual.passthroughRules) {
    rules.push(extra);
  }

  return rules;
}
