import { useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  Code2,
  Plus,
  Shuffle,
  ShieldAlert,
  Sliders,
  Trash2,
} from "lucide-react";
import type { ModelView, ProviderView, RoutingStrategy } from "@/lib/schemas";
import {
  parseRulesToVisual,
  serializeVisualToRules,
  type VisualRoutingRules,
} from "@/lib/routing-rules";
import type { RoutingPolicyRulePayload } from "@/lib/api";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Textarea } from "@/components/ui/textarea";

interface VisualRuleBuilderProps {
  strategy: RoutingStrategy;
  providers: ProviderView[];
  models: ModelView[];
  rules: RoutingPolicyRulePayload[];
  onChange: (nextRules: RoutingPolicyRulePayload[]) => void;
}

export function VisualRuleBuilder({
  strategy,
  providers,
  models,
  rules,
  onChange,
}: VisualRuleBuilderProps) {
  const [advancedMode, setAdvancedMode] = useState(false);
  const [rawJsonDraft, setRawJsonDraft] = useState("");
  const [jsonError, setJsonError] = useState<string | null>(null);
  const [newFallbackSource, setNewFallbackSource] = useState("*");
  const [newFallbackTarget, setNewFallbackTarget] = useState("");

  const visual = parseRulesToVisual(rules);
  const providerSlugs = providers.map((p) => p.slug);
  const uniqueModelIds = Array.from(
    new Set(models.map((m) => m.model_identifier)),
  ).sort();

  const updateVisual = (mutator: (draft: VisualRoutingRules) => VisualRoutingRules) => {
    const next = mutator(parseRulesToVisual(rules));
    onChange(serializeVisualToRules(next));
  };

  const toggleAdvanced = () => {
    if (!advancedMode) {
      setRawJsonDraft(JSON.stringify(rules, null, 2));
      setJsonError(null);
      setAdvancedMode(true);
    } else {
      setAdvancedMode(false);
      setJsonError(null);
    }
  };

  const applyRawJson = (text: string) => {
    setRawJsonDraft(text);
    const trimmed = text.trim();
    if (!trimmed) {
      setJsonError(null);
      onChange([]);
      return;
    }
    try {
      const parsed: unknown = JSON.parse(trimmed);
      if (!Array.isArray(parsed)) {
        setJsonError("Harus berupa JSON array aturan.");
        return;
      }
      setJsonError(null);
      onChange(parsed as RoutingPolicyRulePayload[]);
    } catch {
      setJsonError("Format JSON belum valid.");
    }
  };

  const addPriorityProvider = (slug: string) => {
    if (!slug || visual.providerPriority.includes(slug)) return;
    updateVisual((v) => ({
      ...v,
      providerPriority: [...v.providerPriority, slug],
    }));
  };

  const movePriority = (index: number, delta: -1 | 1) => {
    const target = index + delta;
    if (target < 0 || target >= visual.providerPriority.length) return;
    updateVisual((v) => {
      const next = [...v.providerPriority];
      const [item] = next.splice(index, 1);
      if (item !== undefined) next.splice(target, 0, item);
      return { ...v, providerPriority: next };
    });
  };

  const removePriority = (slug: string) => {
    updateVisual((v) => ({
      ...v,
      providerPriority: v.providerPriority.filter((s) => s !== slug),
    }));
  };

  const setWeight = (slug: string, weight: number) => {
    const safe = Math.max(1, Math.min(1000, Math.round(weight || 1)));
    updateVisual((v) => {
      const exists = v.providerWeights.some((w) => w.providerSlug === slug);
      return {
        ...v,
        providerWeights: exists
          ? v.providerWeights.map((w) =>
              w.providerSlug === slug ? { ...w, weight: safe } : w,
            )
          : [...v.providerWeights, { providerSlug: slug, weight: safe }],
      };
    });
  };

  const removeWeight = (slug: string) => {
    updateVisual((v) => ({
      ...v,
      providerWeights: v.providerWeights.filter((w) => w.providerSlug !== slug),
    }));
  };

  const toggleAllowed = (slug: string) => {
    updateVisual((v) => {
      const has = v.allowedProviders.includes(slug);
      return {
        ...v,
        allowedProviders: has
          ? v.allowedProviders.filter((s) => s !== slug)
          : [...v.allowedProviders, slug],
        excludedProviders: v.excludedProviders.filter((s) => s !== slug),
      };
    });
  };

  const toggleExcluded = (slug: string) => {
    updateVisual((v) => {
      const has = v.excludedProviders.includes(slug);
      return {
        ...v,
        excludedProviders: has
          ? v.excludedProviders.filter((s) => s !== slug)
          : [...v.excludedProviders, slug],
        allowedProviders: v.allowedProviders.filter((s) => s !== slug),
      };
    });
  };

  const addFallbackChain = () => {
    const target = newFallbackTarget.trim();
    if (!target) return;
    updateVisual((v) => {
      const existingIdx = v.fallbackChains.findIndex(
        (c) => c.sourceModel === newFallbackSource,
      );
      if (existingIdx >= 0) {
        const nextChains = [...v.fallbackChains];
        const curr = nextChains[existingIdx];
        if (curr && !curr.fallbackModels.includes(target)) {
          nextChains[existingIdx] = {
            ...curr,
            fallbackModels: [...curr.fallbackModels, target],
          };
        }
        return { ...v, fallbackChains: nextChains };
      }
      return {
        ...v,
        fallbackChains: [
          ...v.fallbackChains,
          { sourceModel: newFallbackSource, fallbackModels: [target] },
        ],
      };
    });
    setNewFallbackTarget("");
  };

  const removeFallbackChain = (idx: number) => {
    updateVisual((v) => ({
      ...v,
      fallbackChains: v.fallbackChains.filter((_, i) => i !== idx),
    }));
  };

  const totalWeight = visual.providerWeights.reduce((acc, w) => acc + w.weight, 0);

  return (
    <div className="space-y-4 rounded-lg border border-border/80 bg-muted/20 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <Label className="text-sm font-semibold">
            Editor Aturan Routing Visual (Tanpa Kode JSON)
          </Label>
          <p className="text-xs text-muted-foreground">
            Susun prioritas provider, bobot traffic, batasan provider, dan fallback
            eksplisit secara klik-dan-pilih.
          </p>
        </div>
        <Button
          type="button"
          size="sm"
          variant={advancedMode ? "secondary" : "outline"}
          onClick={toggleAdvanced}
        >
          <Code2 className="h-3.5 w-3.5" />
          {advancedMode ? "Kembali ke Visual" : "Mode JSON Lanjutan"}
        </Button>
      </div>

      {advancedMode ? (
        <div className="space-y-2">
          <Textarea
            className="min-h-[160px] font-mono text-xs"
            value={rawJsonDraft}
            onChange={(e) => applyRawJson(e.target.value)}
            placeholder="[]"
          />
          {jsonError && <p className="text-xs text-destructive">{jsonError}</p>}
        </div>
      ) : (
        <div className="space-y-4">
          {/* 1. Provider Priority */}
          <div className="space-y-2 rounded-md border border-border/60 bg-background/60 p-3">
            <div className="flex items-center justify-between">
              <div className="flex items-center gap-2 text-xs font-semibold">
                <Sliders className="h-3.5 w-3.5 text-primary" />
                <span>Urutan Prioritas Provider</span>
                {strategy === "priority" && (
                  <Badge variant="info" className="text-[10px]">
                    Digunakan strategi Priority
                  </Badge>
                )}
              </div>
            </div>

            {visual.providerPriority.length === 0 ? (
              <p className="text-xs text-muted-foreground">
                Belum ada urutan prioritas. Klik provider di bawah untuk menambahkan ke antrean.
              </p>
            ) : (
              <div className="space-y-1.5">
                {visual.providerPriority.map((slug, idx) => (
                  <div
                    key={slug}
                    className="flex items-center justify-between rounded border border-border/70 bg-muted/30 px-2.5 py-1.5 text-xs"
                  >
                    <div className="flex items-center gap-2">
                      <Badge variant="outline" className="font-mono text-[10px]">
                        #{idx + 1}
                      </Badge>
                      <span className="font-mono font-medium">{slug}</span>
                    </div>
                    <div className="flex items-center gap-1">
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="h-6 w-6"
                        disabled={idx === 0}
                        onClick={() => movePriority(idx, -1)}
                      >
                        <ArrowUp className="h-3 w-3" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="h-6 w-6"
                        disabled={idx === visual.providerPriority.length - 1}
                        onClick={() => movePriority(idx, 1)}
                      >
                        <ArrowDown className="h-3 w-3" />
                      </Button>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="h-6 w-6 text-destructive"
                        onClick={() => removePriority(slug)}
                      >
                        <Trash2 className="h-3 w-3" />
                      </Button>
                    </div>
                  </div>
                ))}
              </div>
            )}

            <div className="flex flex-wrap gap-1.5 pt-1">
              {providerSlugs
                .filter((s) => !visual.providerPriority.includes(s))
                .map((slug) => (
                  <Button
                    key={slug}
                    type="button"
                    size="sm"
                    variant="outline"
                    className="h-7 text-xs font-mono"
                    onClick={() => addPriorityProvider(slug)}
                  >
                    <Plus className="h-3 w-3" />
                    {slug}
                  </Button>
                ))}
            </div>
          </div>

          {/* 2. Traffic Weights */}
          <div className="space-y-2 rounded-md border border-border/60 bg-background/60 p-3">
            <div className="flex items-center gap-2 text-xs font-semibold">
              <Shuffle className="h-3.5 w-3.5 text-cyan-400" />
              <span>Bobot Pembagian Traffic (Weighted)</span>
              {strategy === "weighted" && (
                <Badge variant="info" className="text-[10px]">
                  Aktif untuk strategi Weighted
                </Badge>
              )}
            </div>

            {visual.providerWeights.length > 0 && (
              <div className="space-y-2">
                {visual.providerWeights.map((w) => {
                  const pct =
                    totalWeight > 0 ? Math.round((w.weight / totalWeight) * 100) : 0;
                  return (
                    <div
                      key={w.providerSlug}
                      className="flex flex-wrap items-center gap-3 rounded border border-border/70 bg-muted/30 px-2.5 py-1.5 text-xs"
                    >
                      <span className="min-w-[110px] font-mono font-medium">
                        {w.providerSlug}
                      </span>
                      <input
                        type="range"
                        min={1}
                        max={100}
                        value={Math.min(100, w.weight)}
                        onChange={(e) =>
                          setWeight(w.providerSlug, Number(e.target.value))
                        }
                        className="h-1.5 flex-1 accent-primary"
                      />
                      <Input
                        type="number"
                        min={1}
                        max={1000}
                        className="h-7 w-20 font-mono text-xs"
                        value={w.weight}
                        onChange={(e) =>
                          setWeight(w.providerSlug, Number(e.target.value))
                        }
                      />
                      <Badge variant="secondary" className="w-12 justify-center font-mono text-[10px]">
                        {pct}%
                      </Badge>
                      <Button
                        type="button"
                        variant="ghost"
                        size="icon"
                        className="h-6 w-6 text-destructive"
                        onClick={() => removeWeight(w.providerSlug)}
                      >
                        <Trash2 className="h-3 w-3" />
                      </Button>
                    </div>
                  );
                })}
              </div>
            )}

            <div className="flex flex-wrap gap-1.5">
              {providerSlugs
                .filter(
                  (s) => !visual.providerWeights.some((w) => w.providerSlug === s),
                )
                .map((slug) => (
                  <Button
                    key={slug}
                    type="button"
                    size="sm"
                    variant="outline"
                    className="h-7 text-xs font-mono"
                    onClick={() => setWeight(slug, 50)}
                  >
                    <Plus className="h-3 w-3" />
                    {slug}
                  </Button>
                ))}
            </div>
          </div>

          {/* 3. Allow / Exclude Provider Restrictions */}
          <div className="space-y-2 rounded-md border border-border/60 bg-background/60 p-3">
            <div className="flex items-center gap-2 text-xs font-semibold">
              <ShieldAlert className="h-3.5 w-3.5 text-amber-400" />
              <span>Filter Provider (Izinkan / Kecualikan)</span>
            </div>
            {providerSlugs.length === 0 ? (
              <p className="text-xs text-muted-foreground">
                Tambahkan provider terlebih dahulu untuk memfilter kandidat.
              </p>
            ) : (
              <div className="grid gap-2 sm:grid-cols-2">
                {providerSlugs.map((slug) => {
                  const isAllowed = visual.allowedProviders.includes(slug);
                  const isExcluded = visual.excludedProviders.includes(slug);
                  return (
                    <div
                      key={slug}
                      className="flex items-center justify-between rounded border border-border/60 px-2.5 py-1.5 text-xs"
                    >
                      <span className="font-mono">{slug}</span>
                      <div className="flex items-center gap-1">
                        <Button
                          type="button"
                          size="sm"
                          variant={isAllowed ? "default" : "outline"}
                          className="h-6 px-2 text-[11px]"
                          onClick={() => toggleAllowed(slug)}
                        >
                          Izinkan
                        </Button>
                        <Button
                          type="button"
                          size="sm"
                          variant={isExcluded ? "destructive" : "outline"}
                          className="h-6 px-2 text-[11px]"
                          onClick={() => toggleExcluded(slug)}
                        >
                          Blokir
                        </Button>
                      </div>
                    </div>
                  );
                })}
              </div>
            )}
          </div>

          {/* 4. Explicit Model Fallback Chain (FR-ROUTE-007) */}
          <div className="space-y-2 rounded-md border border-border/60 bg-background/60 p-3">
            <div className="flex items-center justify-between">
              <span className="text-xs font-semibold">
                Rantai Fallback Model Eksplisit (Anti Silent Substitution)
              </span>
              <Badge variant="outline" className="text-[10px]">
                FR-ROUTE-007
              </Badge>
            </div>

            {visual.fallbackChains.length > 0 && (
              <div className="space-y-1.5">
                {visual.fallbackChains.map((chain, idx) => (
                  <div
                    key={`${chain.sourceModel}-${idx}`}
                    className="flex flex-wrap items-center justify-between gap-2 rounded border border-border/70 bg-muted/30 px-2.5 py-1.5 text-xs"
                  >
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="text-muted-foreground">Jika</span>
                      <Badge variant="secondary" className="font-mono">
                        {chain.sourceModel === "*" ? "Semua Model" : chain.sourceModel}
                      </Badge>
                      <span className="text-muted-foreground">gagal → coba</span>
                      {chain.fallbackModels.map((fm) => (
                        <Badge key={fm} variant="info" className="font-mono">
                          {fm}
                        </Badge>
                      ))}
                    </div>
                    <Button
                      type="button"
                      variant="ghost"
                      size="icon"
                      className="h-6 w-6 text-destructive"
                      onClick={() => removeFallbackChain(idx)}
                    >
                      <Trash2 className="h-3 w-3" />
                    </Button>
                  </div>
                ))}
              </div>
            )}

            <div className="grid gap-2 sm:grid-cols-[1fr_1fr_auto]">
              <select
                className="h-8 rounded-md border border-input bg-background px-2 text-xs"
                value={newFallbackSource}
                onChange={(e) => setNewFallbackSource(e.target.value)}
              >
                <option value="*">Model Asal: Semua Model (*)</option>
                {uniqueModelIds.map((m) => (
                  <option key={m} value={m}>
                    Jika gagal: {m}
                  </option>
                ))}
              </select>

              <select
                className="h-8 rounded-md border border-input bg-background px-2 text-xs"
                value={newFallbackTarget}
                onChange={(e) => setNewFallbackTarget(e.target.value)}
              >
                <option value="">Pilih model cadangan...</option>
                {uniqueModelIds.map((m) => (
                  <option key={m} value={m}>
                    Fallback ke: {m}
                  </option>
                ))}
              </select>

              <Button
                type="button"
                size="sm"
                variant="outline"
                className="h-8"
                disabled={!newFallbackTarget}
                onClick={addFallbackChain}
              >
                <Plus className="h-3.5 w-3.5" />
                Tambah
              </Button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
