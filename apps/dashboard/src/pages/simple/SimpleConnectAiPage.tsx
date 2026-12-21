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
  Sparkles,
  Trash2,
} from "lucide-react";
import {
  batchRegisterModels,
  createProvider,
  deleteProvider,
  discoverProviderModels,
  listModels,
  listProviders,
  testProviderConnection,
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
import type { ConnectionTestResponse } from "@/lib/schemas";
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
  const [successMsg, setSuccessMsg] = useState<string | null>(null);
  const [testMap, setTestMap] = useState<Record<string, ConnectionTestResponse>>(
    {},
  );
  const [discoverBusyId, setDiscoverBusyId] = useState<string | null>(null);

  const presetModelsForSelected = useMemo<ModelPreset[]>(() => {
    if (!selectedPreset) return [];
    return MODEL_PRESET_CATALOG.filter(
      (m) =>
        m.provider_hint === selectedPreset.id ||
        (selectedPreset.provider_type !== "openai_compatible" &&
          m.provider_type === selectedPreset.provider_type),
    );
  }, [selectedPreset]);

  const openPresetModal = (preset: ProviderPreset) => {
    setSelectedPreset(preset);
    setApiKey("");
    setShowKey(false);
    setCustomBaseUrl(preset.base_url);
    setModalError(null);
    const recommended = MODEL_PRESET_CATALOG.filter(
      (m) =>
        m.provider_hint === preset.id ||
        (preset.provider_type !== "openai_compatible" &&
          m.provider_type === preset.provider_type),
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

      // Automatically test connection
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

      // Automatically register checked preset models in one go!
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
      await queryClient.invalidateQueries({ queryKey: ["admin", "monitoring"] });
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

  const handleAutoDiscoverAndImport = async (providerId: string) => {
    setDiscoverBusyId(providerId);
    setSuccessMsg(null);
    try {
      const res = await discoverProviderModels(providerId);
      const unregistered = res.models
        .filter((m) => !m.already_registered)
        .slice(0, 10);
      if (unregistered.length === 0) {
        setSuccessMsg("Semua model dari penyedia ini sudah terdaftar.");
        return;
      }
      const payloads: RegisterModelPayload[] = unregistered.map((item) => {
        const preset = lookupModelPreset(item.model_identifier);
        return {
          provider_id: providerId,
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
      await queryClient.invalidateQueries({ queryKey: ["admin", "models"] });
      setSuccessMsg(
        `Berhasil menemukan & memasang ${batch.created.length} model baru otomatis!`,
      );
    } catch (err) {
      const f = toFriendlyError(err);
      setModalError(f.message);
    } finally {
      setDiscoverBusyId(null);
    }
  };

  const togglePresetModel = (id: string) => {
    setSelectedModelIds((prev) =>
      prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id],
    );
  };

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold tracking-tight">Pasang Layanan AI</h1>
        <p className="text-sm text-muted-foreground">
          Klik penyedia AI di bawah, tempel API Key Anda, dan NEUROUTE otomatis
          menyiapkan koneksi serta model populernya sekaligus.
        </p>
      </div>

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
                          Belum ada model aktif — klik Cari Model Otomatis.
                        </span>
                      ) : (
                        provModels.map((m) => (
                          <Badge
                            key={m.id}
                            variant="secondary"
                            className="text-[11px]"
                          >
                            {m.display_name}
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
                            onClick={() =>
                              void handleAutoDiscoverAndImport(prov.id)
                            }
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
            <DialogDescription>
              {selectedPreset?.docs_hint}
            </DialogDescription>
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
                  <Label htmlFor="simple-base-url" className="text-xs font-semibold">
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
                  <div className="space-y-1.5 rounded-lg border border-border/70 bg-muted/20 p-2.5">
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
