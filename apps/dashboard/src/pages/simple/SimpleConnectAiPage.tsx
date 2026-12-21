import React, { useMemo, useState } from "react";
import { Link } from "react-router-dom";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  ArrowRight,
  Bot,
  CheckCircle2,
  Eye,
  EyeOff,
  Plug,
  RefreshCw,
  Search,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";
import {
  batchRegisterModels,
  createProvider,
  deleteProvider,
  discoverProviderModels,
  listModels,
  listProviders,
  testProviderConnection,
  updateModel,
  type RegisterModelPayload,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { toFriendlyError } from "@/lib/friendly-errors";
import {
  defaultUnknownCapabilities,
  lookupModelPreset,
  MODEL_PRESET_CATALOG,
  PROVIDER_PRESETS,
  type ModelPreset,
  type ProviderPreset,
} from "@/lib/presets";
import type {
  ConnectionTestResponse,
  DiscoveredModelView,
  ProviderView,
} from "@/lib/schemas";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";

const SPECIALTY_MODEL_PATTERN =
  /(tts|image|nano-banana|lyria|robotics|transcribe|computer-use|embedding|whisper|dall-e|audio|moderation)/i;

function rankDiscoveredModels(
  models: DiscoveredModelView[],
): DiscoveredModelView[] {
  return [...models].sort((a, b) => {
    const score = (m: DiscoveredModelView): number => {
      let s = 0;
      const preset = lookupModelPreset(m.model_identifier);
      if (preset && !preset.display_name.includes("(Legacy)")) s -= 100;
      if (m.model_identifier.includes("latest")) s -= 50;
      if (/(flash|chat|pro|sonnet|gpt-4|llama|deepseek|mistral)/i.test(m.model_identifier)) {
        s -= 20;
      }
      if (SPECIALTY_MODEL_PATTERN.test(m.model_identifier)) s += 80;
      if (m.already_registered) s += 15;
      return s;
    };
    const diff = score(a) - score(b);
    return diff !== 0 ? diff : a.model_identifier.localeCompare(b.model_identifier);
  });
}

export function SimpleConnectAiPage() {
  const { hasPermission } = useAuth();
  const queryClient = useQueryClient();
  const canWrite = hasPermission("providers:write");

  const { data: providers = [] } = useQuery({
    queryKey: ["admin", "providers"],
    queryFn: listProviders,
  });

  const { data: models = [] } = useQuery({
    queryKey: ["admin", "models"],
    queryFn: listModels,
  });

  const [selectedPreset, setSelectedPreset] = useState<ProviderPreset | null>(
    null,
  );
  const [apiKey, setApiKey] = useState("");
  const [showKey, setShowKey] = useState(false);
  const [customBaseUrl, setCustomBaseUrl] = useState("");
  const [selectedModelIds, setSelectedModelIds] = useState<string[]>([]);
  const [modalError, setModalError] = useState<string | null>(null);
  const [pageError, setPageError] = useState<string | null>(null);
  const [successMsg, setSuccessMsg] = useState<string | null>(null);
  const [testMap, setTestMap] = useState<Record<string, ConnectionTestResponse>>(
    {},
  );
  const [discoverBusyId, setDiscoverBusyId] = useState<string | null>(null);
  const [discoverTarget, setDiscoverTarget] = useState<ProviderView | null>(
    null,
  );
  const [discoveredModels, setDiscoveredModels] = useState<
    DiscoveredModelView[]
  >([]);
  const [discoverSelectedIds, setDiscoverSelectedIds] = useState<string[]>([]);
  const [discoverQuery, setDiscoverQuery] = useState("");
  const [disablingModelId, setDisablingModelId] = useState<string | null>(null);

  const presetModelsForSelected = useMemo<ModelPreset[]>(() => {
    if (!selectedPreset) return [];
    return MODEL_PRESET_CATALOG.filter(
      (m) =>
        m.provider_hint === selectedPreset.id ||
        (selectedPreset.provider_type !== "openai_compatible" &&
          m.provider_type === selectedPreset.provider_type),
    );
  }, [selectedPreset]);

  const filteredDiscovered = useMemo(() => {
    const q = discoverQuery.trim().toLowerCase();
    if (!q) return discoveredModels;
    return discoveredModels.filter(
      (m) =>
        m.model_identifier.toLowerCase().includes(q) ||
        m.display_name.toLowerCase().includes(q),
    );
  }, [discoveredModels, discoverQuery]);

  const openPresetModal = (preset: ProviderPreset) => {
    setSelectedPreset(preset);
    setApiKey("");
    setShowKey(false);
    setCustomBaseUrl(preset.base_url);
    setModalError(null);
    const recommended = MODEL_PRESET_CATALOG.filter(
      (m) =>
        (m.provider_hint === preset.id ||
          (preset.provider_type !== "openai_compatible" &&
            m.provider_type === preset.provider_type)) &&
        !m.display_name.includes("(Legacy)"),
    ).map((m) => m.model_identifier);
    setSelectedModelIds(recommended.slice(0, 3));
  };

  const makeUniqueSlug = (baseSlug: string): string => {
    const existing = new Set(providers.map((p) => p.slug.toLowerCase()));
    if (!existing.has(baseSlug.toLowerCase())) return baseSlug;
    let i = 2;
    while (existing.has(`${baseSlug}-${i}`)) i += 1;
    return `${baseSlug}-${i}`;
  };

  const connectMutation = useMutation({
    mutationFn: async () => {
      if (!selectedPreset) throw new Error("Pilih layanan AI terlebih dahulu.");
      if (selectedPreset.requires_api_key && !apiKey.trim()) {
        throw new Error(
          "Tempel API Key terlebih dahulu supaya NEUROUTE bisa terhubung.",
        );
      }

      const created = await createProvider({
        name: selectedPreset.name,
        slug: makeUniqueSlug(selectedPreset.slug),
        provider_type: selectedPreset.provider_type,
        auth_type: selectedPreset.auth_type,
        base_url: customBaseUrl.trim() || selectedPreset.base_url,
        timeout_ms: selectedPreset.timeout_ms,
        status: "active",
        api_key: selectedPreset.requires_api_key ? apiKey.trim() : undefined,
      });

      let latencyText = "";
      try {
        const probe = await testProviderConnection(created.id);
        setTestMap((prev) => ({ ...prev, [created.id]: probe }));
        if (probe.success) {
          latencyText = ` (koneksi terverifikasi ${probe.latency_ms} ms)`;
        }
      } catch {
        // Provider still saved; user can re-test anytime
      }

      let addedCount = 0;
      const payloads: RegisterModelPayload[] = presetModelsForSelected
        .filter((m) => selectedModelIds.includes(m.model_identifier))
        .map((m) => ({
          provider_id: created.id,
          model_identifier: m.model_identifier,
          display_name: m.display_name,
          context_window: m.context_window,
          status: "enabled",
          capabilities: m.capabilities,
          pricing:
            m.input_price_per_million || m.output_price_per_million
              ? {
                  currency: "USD",
                  input_price_per_million: m.input_price_per_million,
                  output_price_per_million: m.output_price_per_million,
                  source: m.pricing_source,
                }
              : undefined,
        }));

      if (payloads.length > 0) {
        const batchRes = await batchRegisterModels(payloads, true);
        addedCount = batchRes.created.length;
      }

      return { created, addedCount, latencyText };
    },
    onSuccess: async ({ created, addedCount, latencyText }) => {
      await queryClient.invalidateQueries({ queryKey: ["admin", "providers"] });
      await queryClient.invalidateQueries({ queryKey: ["admin", "models"] });
      await queryClient.invalidateQueries({
        queryKey: ["admin", "monitoring"],
      });
      setPageError(null);
      setSuccessMsg(
        `Berhasil! ${created.name} terpasang${latencyText}${
          addedCount > 0 ? ` dengan ${addedCount} model siap pakai.` : "."
        }`,
      );
      setSelectedPreset(null);
      setApiKey("");
      setModalError(null);
    },
    onError: (err) => {
      const f = toFriendlyError(err);
      setModalError(f.suggestion ? `${f.message} ${f.suggestion}` : f.message);
    },
  });

  const testMutation = useMutation({
    mutationFn: (id: string) => testProviderConnection(id),
    onSuccess: (res) => {
      setTestMap((prev) => ({ ...prev, [res.provider_id]: res }));
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => deleteProvider(id, false),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["admin", "providers"] });
      await queryClient.invalidateQueries({ queryKey: ["admin", "models"] });
    },
  });

  const handleDisableModel = async (modelId: string, modelName: string) => {
    setDisablingModelId(modelId);
    setPageError(null);
    try {
      await updateModel(modelId, { status: "disabled" });
      await queryClient.invalidateQueries({ queryKey: ["admin", "models"] });
      setSuccessMsg(`Model "${modelName}" dinonaktifkan dari daftar aktif.`);
    } catch (err) {
      const f = toFriendlyError(err);
      setPageError(`${f.title}: ${f.message}`);
    } finally {
      setDisablingModelId(null);
    }
  };

  const handleOpenDiscoverDialog = async (prov: ProviderView) => {
    setDiscoverBusyId(prov.id);
    setPageError(null);
    setSuccessMsg(null);
    try {
      const res = await discoverProviderModels(prov.id);
      const ranked = rankDiscoveredModels(res.models);
      setDiscoveredModels(ranked);
      setDiscoverTarget(prov);
      setDiscoverQuery("");
      // Pre-select up to 3 top recommended unregistered chat models
      const suggested = ranked
        .filter(
          (m) =>
            !m.already_registered &&
            !SPECIALTY_MODEL_PATTERN.test(m.model_identifier),
        )
        .slice(0, 3)
        .map((m) => m.model_identifier);
      setDiscoverSelectedIds(suggested);
    } catch (err) {
      const f = toFriendlyError(err);
      setPageError(
        f.suggestion ? `${f.title}: ${f.message} (${f.suggestion})` : `${f.title}: ${f.message}`,
      );
    } finally {
      setDiscoverBusyId(null);
    }
  };

  const importDiscoveredMutation = useMutation({
    mutationFn: async () => {
      if (!discoverTarget) return 0;
      const chosen = discoveredModels.filter(
        (m) =>
          !m.already_registered &&
          discoverSelectedIds.includes(m.model_identifier),
      );
      if (chosen.length === 0) return 0;

      const payloads: RegisterModelPayload[] = chosen.map((item) => {
        const preset = lookupModelPreset(item.model_identifier);
        return {
          provider_id: discoverTarget.id,
          model_identifier: item.model_identifier,
          display_name: preset?.display_name ?? item.display_name,
          context_window: item.context_window ?? preset?.context_window,
          status: "enabled",
          capabilities: preset
            ? preset.capabilities
            : {
                ...defaultUnknownCapabilities(),
                text_input: "supported",
                text_output: "supported",
              },
          pricing:
            preset?.input_price_per_million || preset?.output_price_per_million
              ? {
                  currency: "USD",
                  input_price_per_million: preset.input_price_per_million,
                  output_price_per_million: preset.output_price_per_million,
                  source: preset.pricing_source,
                }
              : undefined,
        };
      });

      const batch = await batchRegisterModels(payloads, true);
      return batch.created.length;
    },
    onSuccess: async (createdCount) => {
      await queryClient.invalidateQueries({ queryKey: ["admin", "models"] });
      setDiscoverTarget(null);
      setDiscoveredModels([]);
      setDiscoverSelectedIds([]);
      setSuccessMsg(
        createdCount > 0
          ? `Berhasil memasang ${createdCount} model baru! Anda bisa langsung mencobanya di Chat AI.`
          : "Tidak ada model baru yang ditambahkan.",
      );
    },
    onError: (err) => {
      const f = toFriendlyError(err);
      setPageError(`${f.title}: ${f.message}`);
    },
  });

  const togglePresetModel = (id: string) => {
    setSelectedModelIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  };

  const toggleDiscoveredModel = (id: string) => {
    setDiscoverSelectedIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  };

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold tracking-tight">Pasang Layanan AI</h1>
        <p className="text-sm text-muted-foreground">
          Klik penyedia AI di bawah, tempel API Key Anda, dan NEUROUTE otomatis
          menyiapkan koneksi serta model aktif terbarunya sekaligus.
        </p>
      </div>

      {pageError && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Kendala Koneksi / Model</AlertTitle>
          <AlertDescription>{pageError}</AlertDescription>
        </Alert>
      )}

      {successMsg && (
        <Alert variant="success">
          <CheckCircle2 className="h-4 w-4" />
          <AlertTitle>Layanan AI Siap Digunakan!</AlertTitle>
          <AlertDescription className="flex flex-wrap items-center justify-between gap-3">
            <span>{successMsg}</span>
            <Button asChild size="sm" variant="secondary">
              <Link to="/playground">
                Coba di Chat AI
                <ArrowRight className="h-3.5 w-3.5" />
              </Link>
            </Button>
          </AlertDescription>
        </Alert>
      )}

      {/* Installed AI Services */}
      {providers.length > 0 && (
        <div className="space-y-3">
          <h2 className="text-sm font-semibold text-muted-foreground">
            AI yang Sudah Terpasang ({providers.length})
          </h2>
          <div className="grid gap-4 md:grid-cols-2">
            {providers.map((prov) => {
              const provModels = models.filter(
                (m) => m.provider_id === prov.id && m.status === "enabled",
              );
              const probe = testMap[prov.id];
              return (
                <Card key={prov.id} className="border-border/80">
                  <CardHeader className="pb-3">
                    <div className="flex items-start justify-between gap-2">
                      <div>
                        <CardTitle className="flex items-center gap-2 text-base">
                          <Bot className="h-4 w-4 text-primary" />
                          {prov.name}
                        </CardTitle>
                        <CardDescription className="mt-0.5 text-xs">
                          {provModels.length} model aktif
                          {probe?.success
                            ? ` · Terhubung (${probe.latency_ms} ms)`
                            : ""}
                        </CardDescription>
                      </div>
                      <Badge
                        variant={
                          prov.status === "active" ? "success" : "outline"
                        }
                      >
                        {prov.status === "active" ? "Aktif" : "Nonaktif"}
                      </Badge>
                    </div>
                  </CardHeader>
                  <CardContent className="space-y-3">
                    <div className="flex flex-wrap gap-1.5">
                      {provModels.length === 0 ? (
                        <span className="text-xs text-muted-foreground">
                          Belum ada model aktif — klik Cari Model Lain.
                        </span>
                      ) : (
                        provModels.map((m) => (
                          <Badge
                            key={m.id}
                            variant="secondary"
                            className="inline-flex items-center gap-1 pr-1.5 text-[11px]"
                          >
                            <span>{m.display_name}</span>
                            {canWrite && (
                              <button
                                type="button"
                                title={`Nonaktifkan ${m.display_name}`}
                                disabled={disablingModelId === m.id}
                                onClick={() =>
                                  void handleDisableModel(m.id, m.display_name)
                                }
                                className="ml-0.5 rounded-full p-0.5 text-muted-foreground hover:bg-destructive/20 hover:text-destructive"
                              >
                                <X className="h-2.5 w-2.5" />
                              </button>
                            )}
                          </Badge>
                        ))
                      )}
                    </div>

                    {probe && !probe.success && (
                      <p className="text-xs text-destructive">
                        Tes koneksi gagal: {probe.message}
                      </p>
                    )}

                    <div className="flex flex-wrap gap-2 pt-1">
                      <Button
                        size="sm"
                        variant="outline"
                        className="h-7 text-xs"
                        onClick={() => testMutation.mutate(prov.id)}
                        disabled={testMutation.isPending}
                      >
                        <Plug className="h-3.5 w-3.5" />
                        Tes Koneksi
                      </Button>
                      {canWrite && (
                        <>
                          <Button
                            size="sm"
                            variant="outline"
                            className="h-7 text-xs"
                            disabled={discoverBusyId === prov.id}
                            onClick={() => void handleOpenDiscoverDialog(prov)}
                          >
                            <RefreshCw
                              className={`h-3.5 w-3.5 ${
                                discoverBusyId === prov.id ? "animate-spin" : ""
                              }`}
                            />
                            Cari Model Lain
                          </Button>
                          <Button
                            size="sm"
                            variant="ghost"
                            className="ml-auto h-7 text-xs text-destructive hover:text-destructive"
                            onClick={() => deleteMutation.mutate(prov.id)}
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                            Hapus
                          </Button>
                        </>
                      )}
                    </div>
                  </CardContent>
                </Card>
              );
            })}
          </div>
        </div>
      )}

      {/* 1-Click Provider Gallery */}
      {canWrite && (
        <div className="space-y-3">
          <h2 className="text-sm font-semibold text-muted-foreground">
            Pilih Layanan AI untuk Dipasang
          </h2>
          <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            {PROVIDER_PRESETS.map((preset) => (
              <button
                key={preset.id}
                type="button"
                onClick={() => openPresetModal(preset)}
                className="group flex flex-col justify-between rounded-xl border border-border/80 bg-card p-4 text-left shadow-sm transition-all hover:-translate-y-0.5 hover:border-primary/60 hover:shadow-md"
              >
                <div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-base font-semibold group-hover:text-primary">
                      {preset.label}
                    </span>
                    <Badge variant="outline" className="text-[10px]">
                      {preset.badge}
                    </Badge>
                  </div>
                  <p className="mt-1.5 text-xs leading-relaxed text-muted-foreground">
                    {preset.description}
                  </p>
                </div>
                <div className="mt-4 flex items-center justify-between text-xs font-medium text-primary">
                  <span>
                    {preset.requires_api_key
                      ? "Tempel API Key"
                      : "Pasang Tanpa API Key"}
                  </span>
                  <ArrowRight className="h-3.5 w-3.5 transition-transform group-hover:translate-x-0.5" />
                </div>
              </button>
            ))}
          </div>
        </div>
      )}

      {/* Interactive Model Picker Dialog ("Cari Model Lain") */}
      <Dialog
        open={discoverTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDiscoverTarget(null);
        }}
      >
        <DialogContent className="max-w-xl">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <RefreshCw className="h-4 w-4 text-primary" />
              Pilih Model Aktif dari {discoverTarget?.name}
            </DialogTitle>
            <DialogDescription>
              Ditemukan {discoveredModels.length} model langsung dari server{" "}
              {discoverTarget?.name}. Centang model chat yang ingin dipasang
              (model populer &amp; terbaru ditempatkan paling atas).
            </DialogDescription>
          </DialogHeader>

          <div className="space-y-3">
            <div className="relative">
              <Search className="absolute left-2.5 top-2.5 h-4 w-4 text-muted-foreground" />
              <Input
                value={discoverQuery}
                onChange={(e) => setDiscoverQuery(e.target.value)}
                placeholder="Cari model (misal: flash, 3.5, pro, latest)..."
                className="pl-9 text-xs"
              />
            </div>

            <div className="max-h-72 space-y-1 overflow-y-auto rounded-lg border border-border/70 bg-muted/20 p-2">
              {filteredDiscovered.length === 0 ? (
                <p className="py-6 text-center text-xs text-muted-foreground">
                  Tidak ada model yang cocok dengan pencarian Anda.
                </p>
              ) : (
                filteredDiscovered.map((item) => {
                  const checked = discoverSelectedIds.includes(
                    item.model_identifier,
                  );
                  const isRecommended =
                    Boolean(lookupModelPreset(item.model_identifier)) &&
                    !lookupModelPreset(
                      item.model_identifier,
                    )?.display_name.includes("(Legacy)");
                  return (
                    <label
                      key={item.model_identifier}
                      className={`flex items-center justify-between gap-2 rounded px-2.5 py-2 text-xs ${
                        item.already_registered
                          ? "cursor-default opacity-60"
                          : "cursor-pointer hover:bg-muted/60"
                      }`}
                    >
                      <div className="flex items-center gap-2.5">
                        <input
                          type="checkbox"
                          disabled={item.already_registered}
                          checked={item.already_registered || checked}
                          onChange={() =>
                            toggleDiscoveredModel(item.model_identifier)
                          }
                          className="h-3.5 w-3.5 accent-primary"
                        />
                        <div>
                          <div className="flex items-center gap-1.5 font-medium">
                            <span>{item.display_name}</span>
                            {isRecommended && (
                              <Badge
                                variant="secondary"
                                className="px-1.5 py-0 text-[9px]"
                              >
                                Disarankan
                              </Badge>
                            )}
                          </div>
                          <div className="font-mono text-[10px] text-muted-foreground">
                            {item.model_identifier}
                          </div>
                        </div>
                      </div>
                      {item.already_registered && (
                        <Badge variant="outline" className="text-[10px]">
                          Sudah Terpasang
                        </Badge>
                      )}
                    </label>
                  );
                })
              )}
            </div>
          </div>

          <DialogFooter>
            <Button
              type="button"
              variant="outline"
              onClick={() => setDiscoverTarget(null)}
            >
              Batal
            </Button>
            <Button
              type="button"
              disabled={
                discoverSelectedIds.length === 0 ||
                importDiscoveredMutation.isPending
              }
              onClick={() => importDiscoveredMutation.mutate()}
            >
              <Sparkles className="h-4 w-4" />
              {importDiscoveredMutation.isPending
                ? "Memasang..."
                : `Pasang ${discoverSelectedIds.length} Model Terpilih`}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* 1-Step Connect + Auto-Import Modal */}
      <Dialog
        open={selectedPreset !== null}
        onOpenChange={(open) => {
          if (!open) setSelectedPreset(null);
        }}
      >
        <DialogContent className="max-w-lg">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-primary" />
              Pasang {selectedPreset?.label}
            </DialogTitle>
            <DialogDescription>{selectedPreset?.docs_hint}</DialogDescription>
          </DialogHeader>

          {selectedPreset && (
            <form
              onSubmit={(e: React.FormEvent) => {
                e.preventDefault();
                setModalError(null);
                connectMutation.mutate();
              }}
              className="space-y-4"
            >
              {modalError && (
                <Alert variant="destructive">
                  <AlertCircle className="h-4 w-4" />
                  <AlertDescription>{modalError}</AlertDescription>
                </Alert>
              )}

              {selectedPreset.requires_api_key ? (
                <div className="space-y-1.5 rounded-lg border border-primary/35 bg-primary/5 p-3.5">
                  <Label htmlFor="simple-api-key" className="font-semibold">
                    Tempel API Key {selectedPreset.label}
                  </Label>
                  <div className="relative">
                    <Input
                      id="simple-api-key"
                      type={showKey ? "text" : "password"}
                      autoComplete="off"
                      autoFocus
                      className="pr-10"
                      value={apiKey}
                      onChange={(e) => setApiKey(e.target.value)}
                      placeholder={selectedPreset.api_key_placeholder}
                      required
                    />
                    <button
                      type="button"
                      onClick={() => setShowKey((prev) => !prev)}
                      className="absolute right-2.5 top-2.5 text-muted-foreground hover:text-foreground"
                    >
                      {showKey ? (
                        <EyeOff className="h-4 w-4" />
                      ) : (
                        <Eye className="h-4 w-4" />
                      )}
                    </button>
                  </div>
                  <p className="text-[11px] text-muted-foreground">
                    Kunci dienkripsi aman di komputer Anda dan tidak pernah
                    dibagikan ke luar.
                  </p>
                </div>
              ) : (
                <div className="space-y-1.5 rounded-lg border border-emerald-500/30 bg-emerald-500/5 p-3">
                  <Label
                    htmlFor="simple-base-url"
                    className="text-xs font-semibold"
                  >
                    Alamat Server Lokal (Tanpa API Key)
                  </Label>
                  <Input
                    id="simple-base-url"
                    value={customBaseUrl}
                    onChange={(e) => setCustomBaseUrl(e.target.value)}
                    placeholder="http://127.0.0.1:11434/v1"
                  />
                </div>
              )}

              {selectedPreset.id === "custom" && (
                <div className="space-y-1.5">
                  <Label htmlFor="custom-url">Alamat Server (Base URL)</Label>
                  <Input
                    id="custom-url"
                    value={customBaseUrl}
                    onChange={(e) => setCustomBaseUrl(e.target.value)}
                    placeholder="https://api.provider.com/v1"
                    required
                  />
                </div>
              )}

              {presetModelsForSelected.length > 0 && (
                <div className="space-y-2">
                  <Label className="text-xs font-semibold">
                    Model Populer yang Langsung Diaktifkan
                  </Label>
                  <div className="max-h-48 space-y-1.5 overflow-y-auto rounded-lg border border-border/70 bg-muted/20 p-2.5">
                    {presetModelsForSelected.map((m) => (
                      <label
                        key={m.model_identifier}
                        className="flex cursor-pointer items-center justify-between gap-2 rounded px-2 py-1.5 text-xs hover:bg-muted/50"
                      >
                        <div className="flex items-center gap-2">
                          <input
                            type="checkbox"
                            checked={selectedModelIds.includes(
                              m.model_identifier,
                            )}
                            onChange={() =>
                              togglePresetModel(m.model_identifier)
                            }
                            className="h-3.5 w-3.5 accent-primary"
                          />
                          <span className="font-medium">{m.display_name}</span>
                        </div>
                        <span className="font-mono text-[10px] text-muted-foreground">
                          {m.input_price_per_million === "0"
                            ? "Gratis (Lokal)"
                            : `~$${m.input_price_per_million}/1M`}
                        </span>
                      </label>
                    ))}
                  </div>
                </div>
              )}

              <DialogFooter>
                <Button
                  type="button"
                  variant="outline"
                  onClick={() => setSelectedPreset(null)}
                >
                  Batal
                </Button>
                <Button type="submit" disabled={connectMutation.isPending}>
                  <Sparkles className="h-4 w-4" />
                  {connectMutation.isPending
                    ? "Menghubungkan & Menyiapkan..."
                    : "Hubungkan & Siapkan AI"}
                </Button>
              </DialogFooter>
            </form>
          )}
        </DialogContent>
      </Dialog>
    </div>
  );
}
