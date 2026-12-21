import React, { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  CheckCircle2,
  Cpu,
  Download,
  Pencil,
  Plus,
  RefreshCw,
  Search,
  Sparkles,
} from "lucide-react";
import {
  ApiRequestError,
  batchRegisterModels,
  discoverProviderModels,
  listModels,
  listProviders,
  registerModel,
  updateModel,
  type RegisterModelPayload,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import {
  defaultUnknownCapabilities,
  lookupModelPreset,
  MODEL_PRESET_CATALOG,
} from "@/lib/presets";
import {
  RegisterModelFormSchema,
  type CapabilityState,
  type DiscoveredModelView,
  type ModelView,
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
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Skeleton } from "@/components/ui/skeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

interface ModelFormState {
  provider_id: string;
  model_identifier: string;
  display_name: string;
  context_window: string;
  status: "enabled" | "disabled";
  streaming: CapabilityState;
  tool_calling: CapabilityState;
  structured_output: CapabilityState;
  image_input: CapabilityState;
  currency: string;
  input_price_per_million: string;
  output_price_per_million: string;
  pricing_source: string;
}

const DEFAULT_FORM: ModelFormState = {
  provider_id: "",
  model_identifier: "",
  display_name: "",
  context_window: "",
  status: "enabled",
  streaming: "unknown",
  tool_calling: "unknown",
  structured_output: "unknown",
  image_input: "unknown",
  currency: "USD",
  input_price_per_million: "",
  output_price_per_million: "",
  pricing_source: "manual",
};

function capBadge(label: string, state: CapabilityState) {
  if (state === "supported") {
    return (
      <Badge key={label} variant="success" className="text-[10px]">
        {label}
      </Badge>
    );
  }
  if (state === "unsupported") {
    return (
      <Badge key={label} variant="destructive" className="text-[10px]">
        No {label}
      </Badge>
    );
  }
  return (
    <Badge key={label} variant="outline" className="text-[10px]">
      {label}: ?
    </Badge>
  );
}

export function ModelsPage() {
  const { hasPermission } = useAuth();
  const queryClient = useQueryClient();
  const canWrite = hasPermission("models:write");
  const canDiscover = hasPermission("providers:test");

  const { data: models = [], isLoading, error } = useQuery({
    queryKey: ["admin", "models"],
    queryFn: listModels,
  });

  const { data: providers = [] } = useQuery({
    queryKey: ["admin", "providers"],
    queryFn: listProviders,
  });

  const [dialogOpen, setDialogOpen] = useState(false);
  const [editing, setEditing] = useState<ModelView | null>(null);
  const [form, setForm] = useState<ModelFormState>(DEFAULT_FORM);
  const [formError, setFormError] = useState<string | null>(null);

  // Auto-Discover & Preset Catalog Dialog State
  const [importOpen, setImportOpen] = useState(false);
  const [importProviderId, setImportProviderId] = useState("");
  const [discovered, setDiscovered] = useState<DiscoveredModelView[]>([]);
  const [discoverFilter, setDiscoverFilter] = useState("");
  const [selectedImportIds, setSelectedImportIds] = useState<Set<string>>(
    new Set(),
  );
  const [applyPresetMetadata, setApplyPresetMetadata] = useState(true);
  const [importBanner, setImportBanner] = useState<string | null>(null);
  const [importError, setImportError] = useState<string | null>(null);

  const selectedImportProvider = useMemo(
    () => providers.find((p) => p.id === importProviderId) ?? null,
    [providers, importProviderId],
  );

  const existingModelIdsForImportProvider = useMemo(() => {
    const set = new Set<string>();
    for (const m of models) {
      if (m.provider_id === importProviderId) {
        set.add(m.model_identifier.toLowerCase());
      }
    }
    return set;
  }, [models, importProviderId]);

  const matchingCatalogPresets = useMemo(() => {
    if (!selectedImportProvider) return MODEL_PRESET_CATALOG;
    return MODEL_PRESET_CATALOG.filter(
      (preset) =>
        preset.provider_type === selectedImportProvider.provider_type ||
        selectedImportProvider.slug
          .toLowerCase()
          .includes(preset.provider_hint.toLowerCase()),
    );
  }, [selectedImportProvider]);

  const discoverMutation = useMutation({
    mutationFn: (providerId: string) => discoverProviderModels(providerId),
    onSuccess: (res) => {
      setImportError(null);
      setDiscovered(res.models);
      setSelectedImportIds(new Set());
    },
    onError: (err) => {
      setImportError(
        err instanceof ApiRequestError
          ? err.message
          : "Gagal menarik daftar model live dari provider.",
      );
    },
  });

  const batchImportMutation = useMutation({
    mutationFn: (payloads: RegisterModelPayload[]) =>
      batchRegisterModels(payloads, true),
    onSuccess: async (res) => {
      setImportError(null);
      setImportBanner(
        `Impor selesai: ${res.created.length} model ditambahkan, ${res.skipped.length} sudah terdaftar, ${res.failed.length} gagal.`,
      );
      setSelectedImportIds(new Set());
      await queryClient.invalidateQueries({ queryKey: ["admin", "models"] });
    },
    onError: (err) => {
      setImportError(
        err instanceof ApiRequestError ? err.message : "Batch impor model gagal.",
      );
    },
  });

  const saveMutation = useMutation({
    mutationFn: async () => {
      const capabilities = {
        text_input: "supported" as CapabilityState,
        text_output: "supported" as CapabilityState,
        image_input: form.image_input,
        audio_input: "unknown" as CapabilityState,
        audio_output: "unknown" as CapabilityState,
        streaming: form.streaming,
        tool_calling: form.tool_calling,
        structured_output: form.structured_output,
      };

      const hasPricing =
        form.input_price_per_million.trim() !== "" ||
        form.output_price_per_million.trim() !== "";
      const pricing = hasPricing
        ? {
            currency: form.currency.trim().toUpperCase(),
            input_price_per_million:
              form.input_price_per_million.trim() || undefined,
            output_price_per_million:
              form.output_price_per_million.trim() || undefined,
            source: form.pricing_source.trim() || undefined,
          }
        : undefined;

      if (editing) {
        return updateModel(editing.id, {
          display_name: form.display_name.trim(),
          context_window: form.context_window.trim()
            ? Number(form.context_window)
            : undefined,
          status: form.status,
          capabilities,
          pricing,
        });
      }

      return registerModel({
        provider_id: form.provider_id,
        model_identifier: form.model_identifier.trim(),
        display_name: form.display_name.trim(),
        context_window: form.context_window.trim()
          ? Number(form.context_window)
          : undefined,
        status: form.status,
        capabilities,
        pricing,
      });
    },
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["admin", "models"] });
      setDialogOpen(false);
      setEditing(null);
      setForm(DEFAULT_FORM);
      setFormError(null);
    },
    onError: (err) => {
      setFormError(
        err instanceof ApiRequestError ? err.message : "Gagal menyimpan model.",
      );
    },
  });

  const openCreate = () => {
    setEditing(null);
    setFormError(null);
    setForm({
      ...DEFAULT_FORM,
      provider_id: providers[0]?.id ?? "",
    });
    setDialogOpen(true);
  };

  const openImportDialog = () => {
    const defaultId = providers[0]?.id ?? "";
    setImportProviderId(defaultId);
    setDiscovered([]);
    setDiscoverFilter("");
    setSelectedImportIds(new Set());
    setImportError(null);
    setImportBanner(null);
    setImportOpen(true);
  };

  const openEdit = (m: ModelView) => {
    setEditing(m);
    setFormError(null);
    setForm({
      provider_id: m.provider_id,
      model_identifier: m.model_identifier,
      display_name: m.display_name,
      context_window: m.context_window ? String(m.context_window) : "",
      status: m.status,
      streaming: m.capabilities.streaming,
      tool_calling: m.capabilities.tool_calling,
      structured_output: m.capabilities.structured_output,
      image_input: m.capabilities.image_input,
      currency: m.active_pricing?.currency ?? "USD",
      input_price_per_million: m.active_pricing?.input_price_per_million ?? "",
      output_price_per_million: m.active_pricing?.output_price_per_million ?? "",
      pricing_source: m.active_pricing?.source ?? "manual",
    });
    setDialogOpen(true);
  };

  const toggleSelectedImport = (modelId: string) => {
    setSelectedImportIds((prev) => {
      const next = new Set(prev);
      if (next.has(modelId)) next.delete(modelId);
      else next.add(modelId);
      return next;
    });
  };

  const handleBatchImportSelected = (source: "discovered" | "catalog") => {
    if (!importProviderId) return;
    const payloads: RegisterModelPayload[] = [];

    if (source === "discovered") {
      for (const item of discovered) {
        if (!selectedImportIds.has(item.model_identifier)) continue;
        const preset = applyPresetMetadata
          ? lookupModelPreset(item.model_identifier)
          : undefined;
        payloads.push({
          provider_id: importProviderId,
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
            preset &&
            (preset.input_price_per_million || preset.output_price_per_million)
              ? {
                  currency: "USD",
                  input_price_per_million: preset.input_price_per_million,
                  output_price_per_million: preset.output_price_per_million,
                  source: preset.pricing_source,
                }
              : undefined,
        });
      }
    } else {
      for (const preset of matchingCatalogPresets) {
        if (!selectedImportIds.has(preset.model_identifier)) continue;
        payloads.push({
          provider_id: importProviderId,
          model_identifier: preset.model_identifier,
          display_name: preset.display_name,
          context_window: preset.context_window,
          status: "enabled",
          capabilities: preset.capabilities,
          pricing:
            preset.input_price_per_million || preset.output_price_per_million
              ? {
                  currency: "USD",
                  input_price_per_million: preset.input_price_per_million,
                  output_price_per_million: preset.output_price_per_million,
                  source: preset.pricing_source,
                }
              : undefined,
        });
      }
    }

    if (payloads.length === 0) return;
    batchImportMutation.mutate(payloads);
  };

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    setFormError(null);
    const parsed = RegisterModelFormSchema.safeParse(form);
    if (!parsed.success) {
      setFormError(
        parsed.error.issues[0]?.message ?? "Periksa kembali isian model.",
      );
      return;
    }
    saveMutation.mutate();
  };

  const filteredDiscovered = discovered.filter((d) =>
    d.model_identifier.toLowerCase().includes(discoverFilter.trim().toLowerCase()),
  );

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            Models &amp; Pricing
          </h1>
          <p className="text-sm text-muted-foreground">
            Tarik daftar model otomatis dari provider atau impor dari katalog
            preset dalam 1 klik. Harga historis tetap immutable (FR-MOD-004).
          </p>
        </div>
        {canWrite && (
          <div className="flex flex-wrap gap-2">
            <Button
              onClick={openImportDialog}
              disabled={providers.length === 0}
            >
              <Sparkles className="h-4 w-4" />
              Auto-Discover / Katalog Model
            </Button>
            <Button
              variant="outline"
              onClick={openCreate}
              disabled={providers.length === 0}
            >
              <Plus className="h-4 w-4" />
              Tambah Manual
            </Button>
          </div>
        )}
      </div>

      {importBanner && (
        <Alert variant="success">
          <CheckCircle2 className="h-4 w-4" />
          <AlertTitle>Impor Model Selesai</AlertTitle>
          <AlertDescription>{importBanner}</AlertDescription>
        </Alert>
      )}

      {error && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Gagal memuat model</AlertTitle>
          <AlertDescription>
            {error instanceof Error ? error.message : "Unknown error."}
          </AlertDescription>
        </Alert>
      )}

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2 text-base">
            <Cpu className="h-4 w-4 text-primary" />
            Model Terdaftar ({models.length})
          </CardTitle>
          <CardDescription>
            Kapabilitas bertanda `?` berstatus Unknown dan tidak pernah dianggap
            Supported (FR-MOD-002).
          </CardDescription>
        </CardHeader>
        <CardContent>
          {isLoading ? (
            <Skeleton className="h-40 w-full" />
          ) : models.length === 0 ? (
            <p className="py-10 text-center text-sm text-muted-foreground">
              Belum ada model terdaftar. Klik{" "}
              <strong>Auto-Discover / Katalog Model</strong> untuk mengimpor
              model secara otomatis tanpa mengetik manual.
            </p>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Model</TableHead>
                  <TableHead>Provider</TableHead>
                  <TableHead>Capabilities</TableHead>
                  <TableHead>Pricing (per 1M tokens)</TableHead>
                  <TableHead>Status</TableHead>
                  {canWrite && <TableHead className="text-right">Edit</TableHead>}
                </TableRow>
              </TableHeader>
              <TableBody>
                {models.map((m) => (
                  <TableRow key={m.id}>
                    <TableCell>
                      <div className="font-medium">{m.display_name}</div>
                      <div className="font-mono text-xs text-muted-foreground">
                        {m.model_identifier}
                        {m.context_window
                          ? ` · ${m.context_window.toLocaleString()} ctx`
                          : ""}
                      </div>
                    </TableCell>
                    <TableCell>
                      <Badge variant="secondary">{m.provider_slug}</Badge>
                    </TableCell>
                    <TableCell>
                      <div className="flex flex-wrap gap-1">
                        {capBadge("Stream", m.capabilities.streaming)}
                        {capBadge("Tools", m.capabilities.tool_calling)}
                        {capBadge("JSON", m.capabilities.structured_output)}
                        {capBadge("Vision", m.capabilities.image_input)}
                      </div>
                    </TableCell>
                    <TableCell className="font-mono text-xs">
                      {m.active_pricing ? (
                        <div>
                          <div>
                            In: {m.active_pricing.currency}{" "}
                            {m.active_pricing.input_price_per_million ?? "—"}
                          </div>
                          <div>
                            Out: {m.active_pricing.currency}{" "}
                            {m.active_pricing.output_price_per_million ?? "—"}
                          </div>
                        </div>
                      ) : (
                        <span className="text-muted-foreground">Unpriced</span>
                      )}
                    </TableCell>
                    <TableCell>
                      <Badge
                        variant={m.status === "enabled" ? "success" : "outline"}
                      >
                        {m.status}
                      </Badge>
                    </TableCell>
                    {canWrite && (
                      <TableCell className="text-right">
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() => openEdit(m)}
                        >
                          <Pencil className="h-3.5 w-3.5" />
                        </Button>
                      </TableCell>
                    )}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>

      {/* Auto-Discover & Curated Preset Import Dialog */}
      <Dialog open={importOpen} onOpenChange={setImportOpen}>
        <DialogContent className="max-h-[90vh] max-w-2xl overflow-y-auto">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <Sparkles className="h-4 w-4 text-primary" />
              Auto-Discover &amp; Katalog Preset Model
            </DialogTitle>
            <DialogDescription>
              Pilih provider, lalu tarik daftar model live dari API provider atau
              centang model dari katalog referensi bawaan.
            </DialogDescription>
          </DialogHeader>

          <div className="space-y-4">
            <div className="flex flex-wrap items-end gap-3">
              <div className="min-w-[220px] flex-1 space-y-1.5">
                <Label>Target Provider</Label>
                <Select
                  value={importProviderId}
                  onValueChange={(val) => {
                    setImportProviderId(val);
                    setDiscovered([]);
                    setSelectedImportIds(new Set());
                  }}
                >
                  <SelectTrigger>
                    <SelectValue placeholder="Pilih provider" />
                  </SelectTrigger>
                  <SelectContent>
                    {providers.map((p) => (
                      <SelectItem key={p.id} value={p.id}>
                        {p.name} ({p.slug} · {p.provider_type})
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>
              {canDiscover && (
                <Button
                  type="button"
                  onClick={() =>
                    importProviderId && discoverMutation.mutate(importProviderId)
                  }
                  disabled={!importProviderId || discoverMutation.isPending}
                >
                  <RefreshCw
                    className={`h-4 w-4 ${discoverMutation.isPending ? "animate-spin" : ""}`}
                  />
                  {discoverMutation.isPending
                    ? "Menarik model live..."
                    : "Tarik Model Live dari API"}
                </Button>
              )}
            </div>

            {importError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertDescription>{importError}</AlertDescription>
              </Alert>
            )}

            <Tabs defaultValue="catalog" className="w-full">
              <TabsList className="grid w-full grid-cols-2">
                <TabsTrigger value="catalog">
                  Katalog Preset ({matchingCatalogPresets.length})
                </TabsTrigger>
                <TabsTrigger value="live">
                  Hasil Auto-Discover Live ({discovered.length})
                </TabsTrigger>
              </TabsList>

              <TabsContent value="catalog" className="mt-3 space-y-3">
                <p className="text-xs text-muted-foreground">
                  Referensi bawaan dengan context window, kapabilitas standar,
                  dan estimasi harga USD per 1M token (dapat diubah kapan saja).
                </p>
                <div className="max-h-72 space-y-1.5 overflow-y-auto pr-1">
                  {matchingCatalogPresets.map((preset) => {
                    const alreadyExists = existingModelIdsForImportProvider.has(
                      preset.model_identifier.toLowerCase(),
                    );
                    const checked = selectedImportIds.has(
                      preset.model_identifier,
                    );
                    return (
                      <label
                        key={preset.model_identifier}
                        className="flex cursor-pointer items-center justify-between gap-3 rounded-md border border-border/70 bg-muted/20 px-3 py-2 text-xs hover:bg-muted/40"
                      >
                        <div className="flex items-center gap-2.5">
                          <input
                            type="checkbox"
                            disabled={alreadyExists}
                            checked={checked}
                            onChange={() =>
                              toggleSelectedImport(preset.model_identifier)
                            }
                            className="h-3.5 w-3.5 accent-primary"
                          />
                          <div>
                            <div className="font-medium">
                              {preset.display_name}{" "}
                              <span className="font-mono text-[11px] text-muted-foreground">
                                ({preset.model_identifier})
                              </span>
                            </div>
                            <div className="text-[11px] text-muted-foreground">
                              {preset.context_window.toLocaleString()} ctx · In $
                              {preset.input_price_per_million ?? "0"} / Out $
                              {preset.output_price_per_million ?? "0"} per 1M
                            </div>
                          </div>
                        </div>
                        {alreadyExists ? (
                          <Badge variant="outline" className="text-[10px]">
                            Terdaftar
                          </Badge>
                        ) : (
                          <Badge variant="secondary" className="text-[10px]">
                            Siap Impor
                          </Badge>
                        )}
                      </label>
                    );
                  })}
                </div>
                <div className="flex justify-end">
                  <Button
                    type="button"
                    disabled={
                      selectedImportIds.size === 0 ||
                      batchImportMutation.isPending
                    }
                    onClick={() => handleBatchImportSelected("catalog")}
                  >
                    <Download className="h-4 w-4" />
                    {batchImportMutation.isPending
                      ? "Mengimpor..."
                      : `Impor ${selectedImportIds.size} Model Terpilih`}
                  </Button>
                </div>
              </TabsContent>

              <TabsContent value="live" className="mt-3 space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="relative flex-1">
                    <Search className="pointer-events-none absolute left-2.5 top-2.5 h-3.5 w-3.5 text-muted-foreground" />
                    <Input
                      className="h-8 pl-8 text-xs"
                      placeholder="Cari model hasil discovery..."
                      value={discoverFilter}
                      onChange={(e) => setDiscoverFilter(e.target.value)}
                    />
                  </div>
                  <label className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    <input
                      type="checkbox"
                      checked={applyPresetMetadata}
                      onChange={(e) => setApplyPresetMetadata(e.target.checked)}
                      className="h-3.5 w-3.5 accent-primary"
                    />
                    <span>Lengkapi harga/kapabilitas dari referensi jika cocok</span>
                  </label>
                </div>

                {discovered.length === 0 ? (
                  <p className="py-8 text-center text-xs text-muted-foreground">
                    Klik tombol <strong>Tarik Model Live dari API</strong> di
                    atas untuk membaca model langsung dari endpoint provider.
                  </p>
                ) : (
                  <div className="max-h-72 space-y-1.5 overflow-y-auto pr-1">
                    {filteredDiscovered.map((item) => {
                      const preset = lookupModelPreset(item.model_identifier);
                      const checked = selectedImportIds.has(
                        item.model_identifier,
                      );
                      return (
                        <label
                          key={item.model_identifier}
                          className="flex cursor-pointer items-center justify-between gap-3 rounded-md border border-border/70 bg-muted/20 px-3 py-2 text-xs hover:bg-muted/40"
                        >
                          <div className="flex items-center gap-2.5">
                            <input
                              type="checkbox"
                              disabled={item.already_registered}
                              checked={checked}
                              onChange={() =>
                                toggleSelectedImport(item.model_identifier)
                              }
                              className="h-3.5 w-3.5 accent-primary"
                            />
                            <div>
                              <div className="font-mono font-medium">
                                {item.model_identifier}
                              </div>
                              <div className="text-[11px] text-muted-foreground">
                                {item.display_name}
                                {item.context_window
                                  ? ` · ${item.context_window.toLocaleString()} ctx`
                                  : ""}
                                {preset ? " · Cocok referensi preset" : " · Capability Unknown (aman)"}
                              </div>
                            </div>
                          </div>
                          {item.already_registered ? (
                            <Badge variant="outline" className="text-[10px]">
                              Terdaftar
                            </Badge>
                          ) : preset ? (
                            <Badge variant="info" className="text-[10px]">
                              + Preset
                            </Badge>
                          ) : (
                            <Badge variant="secondary" className="text-[10px]">
                              Live
                            </Badge>
                          )}
                        </label>
                      );
                    })}
                  </div>
                )}

                <div className="flex justify-end">
                  <Button
                    type="button"
                    disabled={
                      selectedImportIds.size === 0 ||
                      batchImportMutation.isPending
                    }
                    onClick={() => handleBatchImportSelected("discovered")}
                  >
                    <Download className="h-4 w-4" />
                    {batchImportMutation.isPending
                      ? "Mengimpor..."
                      : `Impor ${selectedImportIds.size} Model Live`}
                  </Button>
                </div>
              </TabsContent>
            </Tabs>
          </div>
        </DialogContent>
      </Dialog>

      {/* Manual Register / Edit Model Dialog */}
      <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
        <DialogContent className="max-h-[90vh] max-w-xl overflow-y-auto">
          <DialogHeader>
            <DialogTitle>
              {editing ? `Edit Model: ${editing.display_name}` : "Tambah Model Manual"}
            </DialogTitle>
            <DialogDescription>
              Pembaruan harga selalu membuat baris pricing historis baru (effective_from).
            </DialogDescription>
          </DialogHeader>

          <form onSubmit={handleSubmit} className="space-y-4">
            {formError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertDescription>{formError}</AlertDescription>
              </Alert>
            )}

            <div className="grid gap-4 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label>Provider</Label>
                <Select
                  value={form.provider_id}
                  onValueChange={(val) =>
                    setForm((f) => ({ ...f, provider_id: val }))
                  }
                  disabled={editing !== null}
                >
                  <SelectTrigger>
                    <SelectValue placeholder="Pilih provider" />
                  </SelectTrigger>
                  <SelectContent>
                    {providers.map((p) => (
                      <SelectItem key={p.id} value={p.id}>
                        {p.name} ({p.slug})
                      </SelectItem>
                    ))}
                  </SelectContent>
                </Select>
              </div>

              <div className="space-y-1.5">
                <Label>Status</Label>
                <Select
                  value={form.status}
                  onValueChange={(val) =>
                    setForm((f) => ({
                      ...f,
                      status: val as "enabled" | "disabled",
                    }))
                  }
                >
                  <SelectTrigger>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="enabled">Enabled</SelectItem>
                    <SelectItem value="disabled">Disabled</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>

            <div className="grid gap-4 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label htmlFor="mod-id">Model Identifier</Label>
                <Input
                  id="mod-id"
                  value={form.model_identifier}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, model_identifier: e.target.value }))
                  }
                  placeholder="gpt-4o-mini"
                  disabled={editing !== null}
                  required
                />
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="mod-name">Display Name</Label>
                <Input
                  id="mod-name"
                  value={form.display_name}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, display_name: e.target.value }))
                  }
                  placeholder="GPT-4o Mini"
                  required
                />
              </div>
            </div>

            <div className="space-y-1.5">
              <Label htmlFor="mod-ctx">Context Window (opsional)</Label>
              <Input
                id="mod-ctx"
                type="number"
                value={form.context_window}
                onChange={(e) =>
                  setForm((f) => ({ ...f, context_window: e.target.value }))
                }
                placeholder="128000"
              />
            </div>

            <div className="grid gap-3 sm:grid-cols-2">
              {(
                [
                  ["streaming", "Streaming (SSE)"],
                  ["tool_calling", "Tool Calling"],
                  ["structured_output", "Structured Output"],
                  ["image_input", "Vision / Image Input"],
                ] as const
              ).map(([field, label]) => (
                <div key={field} className="space-y-1.5">
                  <Label>{label}</Label>
                  <Select
                    value={form[field]}
                    onValueChange={(val) =>
                      setForm((f) => ({ ...f, [field]: val as CapabilityState }))
                    }
                  >
                    <SelectTrigger>
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="supported">Supported</SelectItem>
                      <SelectItem value="unsupported">Unsupported</SelectItem>
                      <SelectItem value="unknown">Unknown</SelectItem>
                    </SelectContent>
                  </Select>
                </div>
              ))}
            </div>

            <div className="rounded-md border border-border/70 p-3">
              <div className="mb-3 text-xs font-semibold uppercase tracking-wider text-muted-foreground">
                Immutable Historical Pricing (per 1M tokens)
              </div>
              <div className="grid gap-3 sm:grid-cols-3">
                <div className="space-y-1">
                  <Label htmlFor="mod-curr">Currency</Label>
                  <Input
                    id="mod-curr"
                    maxLength={3}
                    value={form.currency}
                    onChange={(e) =>
                      setForm((f) => ({ ...f, currency: e.target.value }))
                    }
                  />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="mod-in">Input / 1M</Label>
                  <Input
                    id="mod-in"
                    value={form.input_price_per_million}
                    onChange={(e) =>
                      setForm((f) => ({
                        ...f,
                        input_price_per_million: e.target.value,
                      }))
                    }
                    placeholder="0.15"
                  />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="mod-out">Output / 1M</Label>
                  <Input
                    id="mod-out"
                    value={form.output_price_per_million}
                    onChange={(e) =>
                      setForm((f) => ({
                        ...f,
                        output_price_per_million: e.target.value,
                      }))
                    }
                    placeholder="0.60"
                  />
                </div>
              </div>
            </div>

            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setDialogOpen(false)}
              >
                Batal
              </Button>
              <Button type="submit" disabled={saveMutation.isPending}>
                {saveMutation.isPending ? "Menyimpan..." : "Simpan Model"}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
