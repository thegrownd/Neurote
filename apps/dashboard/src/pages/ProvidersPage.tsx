import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  CheckCircle2,
  Pencil,
  Plug,
  Plus,
  Server,
  Sparkles,
  Trash2,
  Zap,
} from "lucide-react";
import {
  ApiRequestError,
  createProvider,
  deleteProvider,
  listProviders,
  testProviderConnection,
  updateProvider,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { PROVIDER_PRESETS, type ProviderPreset } from "@/lib/presets";
import {
  CreateProviderFormSchema,
  type ConnectionTestResponse,
  type ProviderType,
  type ProviderView,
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

interface FormState {
  name: string;
  slug: string;
  provider_type: ProviderType;
  auth_type: "bearer" | "api_key_header" | "none";
  base_url: string;
  timeout_ms: string;
  status: "active" | "disabled";
  api_key: string;
  auto_test: boolean;
}

const INITIAL_FORM: FormState = {
  name: "",
  slug: "",
  provider_type: "openai",
  auth_type: "bearer",
  base_url: "https://api.openai.com/v1",
  timeout_ms: "30000",
  status: "active",
  api_key: "",
  auto_test: true,
};

export function ProvidersPage() {
  const { hasPermission } = useAuth();
  const queryClient = useQueryClient();

  const canWrite = hasPermission("providers:write");
  const canTest = hasPermission("providers:test");

  const { data: providers = [], isLoading, error } = useQuery({
    queryKey: ["admin", "providers"],
    queryFn: listProviders,
  });

  const [dialogOpen, setDialogOpen] = useState(false);
  const [editing, setEditing] = useState<ProviderView | null>(null);
  const [activePreset, setActivePreset] = useState<ProviderPreset | null>(null);
  const [form, setForm] = useState<FormState>(INITIAL_FORM);
  const [formError, setFormError] = useState<string | null>(null);
  const [testResults, setTestResults] = useState<
    Record<string, ConnectionTestResponse>
  >({});
  const [bannerError, setBannerError] = useState<string | null>(null);

  const saveMutation = useMutation({
    mutationFn: async () => {
      if (editing) {
        return updateProvider(editing.id, {
          name: form.name.trim(),
          base_url: form.base_url.trim() || undefined,
          timeout_ms: Number(form.timeout_ms),
          status: form.status,
          api_key: form.api_key.trim() ? form.api_key.trim() : undefined,
        });
      }

      const created = await createProvider({
        name: form.name.trim(),
        slug: form.slug.trim(),
        provider_type: form.provider_type,
        auth_type: form.auth_type,
        base_url: form.base_url.trim() || undefined,
        timeout_ms: Number(form.timeout_ms),
        status: form.status,
        api_key:
          form.auth_type === "none"
            ? undefined
            : form.api_key.trim() || undefined,
      });

      if (form.auto_test && canTest) {
        try {
          const testRes = await testProviderConnection(created.id);
          setTestResults((prev) => ({ ...prev, [created.id]: testRes }));
        } catch {
          // Keep created provider even if initial probe times out
        }
      }

      return created;
    },
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ["admin", "providers"] });
      await queryClient.invalidateQueries({ queryKey: ["admin", "monitoring"] });
      setDialogOpen(false);
      setEditing(null);
      setActivePreset(null);
      setForm(INITIAL_FORM);
      setFormError(null);
    },
    onError: (err) => {
      setFormError(
        err instanceof ApiRequestError ? err.message : "Gagal menyimpan provider.",
      );
    },
  });

  const deleteMutation = useMutation({
    mutationFn: (id: string) => deleteProvider(id, false),
    onSuccess: async () => {
      setBannerError(null);
      await queryClient.invalidateQueries({ queryKey: ["admin", "providers"] });
      await queryClient.invalidateQueries({ queryKey: ["admin", "monitoring"] });
    },
    onError: (err) => {
      setBannerError(
        err instanceof ApiRequestError ? err.message : "Gagal menghapus provider.",
      );
    },
  });

  const testMutation = useMutation({
    mutationFn: (id: string) => testProviderConnection(id),
    onSuccess: (res) => {
      setBannerError(null);
      setTestResults((prev) => ({ ...prev, [res.provider_id]: res }));
      void queryClient.invalidateQueries({ queryKey: ["admin", "monitoring"] });
    },
    onError: (err) => {
      setBannerError(
        err instanceof ApiRequestError
          ? err.message
          : "Tes koneksi provider gagal.",
      );
    },
  });

  const makeUniqueSlug = (baseSlug: string): string => {
    const existing = new Set(providers.map((p) => p.slug.toLowerCase()));
    if (!existing.has(baseSlug.toLowerCase())) return baseSlug;
    let idx = 2;
    while (existing.has(`${baseSlug}-${idx}`)) idx += 1;
    return `${baseSlug}-${idx}`;
  };

  const openFromPreset = (preset: ProviderPreset) => {
    setEditing(null);
    setActivePreset(preset);
    setFormError(null);
    setForm({
      name: preset.name,
      slug: makeUniqueSlug(preset.slug),
      provider_type: preset.provider_type,
      auth_type: preset.auth_type,
      base_url: preset.base_url,
      timeout_ms: String(preset.timeout_ms),
      status: "active",
      api_key: "",
      auto_test: true,
    });
    setDialogOpen(true);
  };

  const openEdit = (provider: ProviderView) => {
    setEditing(provider);
    setActivePreset(null);
    setFormError(null);
    const normalizedAuth =
      provider.auth_type === "api_key_header" || provider.auth_type === "none"
        ? provider.auth_type
        : "bearer";
    setForm({
      name: provider.name,
      slug: provider.slug,
      provider_type: provider.provider_type,
      auth_type: normalizedAuth,
      base_url: provider.base_url,
      timeout_ms: String(provider.timeout_ms),
      status: provider.status,
      api_key: "",
      auto_test: false,
    });
    setDialogOpen(true);
  };

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    setFormError(null);

    const parsed = CreateProviderFormSchema.safeParse({
      name: form.name,
      slug: editing ? editing.slug : form.slug,
      provider_type: form.provider_type,
      auth_type: form.auth_type,
      base_url: form.base_url || undefined,
      timeout_ms: form.timeout_ms,
      status: form.status,
      api_key: form.api_key || undefined,
    });

    if (!parsed.success) {
      setFormError(
        parsed.error.issues[0]?.message ?? "Periksa kembali isian provider.",
      );
      return;
    }

    if (!editing && form.auth_type !== "none" && !form.api_key.trim()) {
      setFormError("Tempel API key terlebih dahulu (atau pilih Auth = None untuk endpoint lokal).");
      return;
    }

    saveMutation.mutate();
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">AI Providers</h1>
          <p className="text-sm text-muted-foreground">
            Klik preset provider di bawah, tempel API key Anda, dan NEUROUTE
            mengenkripsi kredensial dengan AEAD serta memvalidasi SSRF secara otomatis.
          </p>
        </div>
        {canWrite && (
          <Button
            onClick={() =>
              openFromPreset(PROVIDER_PRESETS[PROVIDER_PRESETS.length - 1]!)
            }
            variant="outline"
          >
            <Plus className="h-4 w-4" />
            Custom Provider
          </Button>
        )}
      </div>

      {/* 1-Click Provider Preset Gallery */}
      {canWrite && (
        <Card className="border-primary/25">
          <CardHeader className="pb-3">
            <CardTitle className="flex items-center gap-2 text-base">
              <Sparkles className="h-4 w-4 text-primary" />
              Hubungkan Provider dalam 1 Klik (Tinggal Tempel API Key)
            </CardTitle>
            <CardDescription>
              URL endpoint, tipe adapter, dan timeout sudah terisi otomatis.
              Pilih salah satu provider di bawah untuk langsung menempel API key Anda.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
              {PROVIDER_PRESETS.map((preset) => (
                <button
                  key={preset.id}
                  type="button"
                  onClick={() => openFromPreset(preset)}
                  className="group flex flex-col justify-between rounded-lg border border-border/70 bg-muted/20 p-3.5 text-left transition-all hover:border-primary/60 hover:bg-primary/5"
                >
                  <div>
                    <div className="flex items-center justify-between gap-2">
                      <span className="text-sm font-semibold group-hover:text-primary">
                        {preset.label}
                      </span>
                      <Badge variant="outline" className="text-[10px]">
                        {preset.badge}
                      </Badge>
                    </div>
                    <p className="mt-1 text-xs text-muted-foreground">
                      {preset.description}
                    </p>
                  </div>
                  <div className="mt-3 flex items-center justify-between text-[11px] text-muted-foreground">
                    <span className="truncate font-mono">{preset.base_url}</span>
                    <span className="ml-2 shrink-0 font-medium text-primary">
                      + Tempel Key
                    </span>
                  </div>
                </button>
              ))}
            </div>
          </CardContent>
        </Card>
      )}

      {bannerError && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Operasi Gagal</AlertTitle>
          <AlertDescription>{bannerError}</AlertDescription>
        </Alert>
      )}

      {error && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Gagal memuat provider</AlertTitle>
          <AlertDescription>
            {error instanceof Error ? error.message : "Unknown error."}
          </AlertDescription>
        </Alert>
      )}

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2 text-base">
            <Server className="h-4 w-4 text-primary" />
            Provider Terhubung ({providers.length})
          </CardTitle>
          <CardDescription>
            API key disimpan terenkripsi di PostgreSQL dan tidak pernah dikirim
            kembali ke browser.
          </CardDescription>
        </CardHeader>
        <CardContent>
          {isLoading ? (
            <Skeleton className="h-40 w-full" />
          ) : providers.length === 0 ? (
            <p className="py-10 text-center text-sm text-muted-foreground">
              Belum ada provider yang terhubung. Klik salah satu kartu preset di
              atas untuk menempel API key pertama Anda.
            </p>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Provider</TableHead>
                  <TableHead>Adapter</TableHead>
                  <TableHead>Base URL</TableHead>
                  <TableHead>Credential</TableHead>
                  <TableHead>Status</TableHead>
                  <TableHead>Last Test</TableHead>
                  <TableHead className="text-right">Aksi</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {providers.map((p) => {
                  const probe = testResults[p.id];
                  return (
                    <TableRow key={p.id}>
                      <TableCell>
                        <div className="font-medium">{p.name}</div>
                        <div className="font-mono text-xs text-muted-foreground">
                          {p.slug}
                        </div>
                      </TableCell>
                      <TableCell>
                        <Badge variant="secondary">{p.provider_type}</Badge>
                      </TableCell>
                      <TableCell className="max-w-[220px] truncate font-mono text-xs text-muted-foreground">
                        {p.base_url}
                      </TableCell>
                      <TableCell>
                        {p.has_credential ? (
                          <Badge variant="success">
                            AEAD ({p.credential_key_version ?? "v1"})
                          </Badge>
                        ) : p.auth_type === "none" ? (
                          <Badge variant="outline">No Auth (Local)</Badge>
                        ) : (
                          <Badge variant="warning">Belum ada key</Badge>
                        )}
                      </TableCell>
                      <TableCell>
                        <Badge
                          variant={p.status === "active" ? "success" : "outline"}
                        >
                          {p.status}
                        </Badge>
                      </TableCell>
                      <TableCell>
                        {probe ? (
                          <div className="flex items-center gap-1.5 text-xs">
                            {probe.success ? (
                              <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400" />
                            ) : (
                              <AlertCircle className="h-3.5 w-3.5 text-red-400" />
                            )}
                            <span className="font-mono">
                              {probe.success
                                ? `${probe.latency_ms} ms`
                                : (probe.error_code ?? "FAILED")}
                            </span>
                          </div>
                        ) : (
                          <span className="text-xs text-muted-foreground">—</span>
                        )}
                      </TableCell>
                      <TableCell className="text-right">
                        <div className="flex justify-end gap-1.5">
                          {canTest && (
                            <Button
                              size="sm"
                              variant="outline"
                              onClick={() => testMutation.mutate(p.id)}
                              disabled={testMutation.isPending}
                            >
                              <Plug className="h-3.5 w-3.5" />
                              Test
                            </Button>
                          )}
                          {canWrite && (
                            <>
                              <Button
                                size="sm"
                                variant="ghost"
                                onClick={() => openEdit(p)}
                              >
                                <Pencil className="h-3.5 w-3.5" />
                              </Button>
                              <Button
                                size="sm"
                                variant="ghost"
                                className="text-destructive hover:text-destructive"
                                onClick={() => deleteMutation.mutate(p.id)}
                                disabled={deleteMutation.isPending}
                              >
                                <Trash2 className="h-3.5 w-3.5" />
                              </Button>
                            </>
                          )}
                        </div>
                      </TableCell>
                    </TableRow>
                  );
                })}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>

      {/* Create / Edit Provider Dialog */}
      <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
        <DialogContent className="max-w-lg">
          <DialogHeader>
            <DialogTitle>
              {editing
                ? `Edit Provider: ${editing.name}`
                : activePreset
                  ? `Hubungkan ${activePreset.label}`
                  : "Tambah AI Provider"}
            </DialogTitle>
            <DialogDescription>
              {editing
                ? "Kosongkan kolom API Key jika hanya ingin mengubah nama, URL, atau status."
                : (activePreset?.docs_hint ??
                  "API key langsung dienkripsi AES-256-GCM sebelum disimpan.")}
            </DialogDescription>
          </DialogHeader>

          <form onSubmit={handleSubmit} className="space-y-4">
            {formError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertDescription>{formError}</AlertDescription>
              </Alert>
            )}

            {/* Most important field first: Paste API Key! */}
            {form.auth_type !== "none" && (
              <div className="space-y-1.5 rounded-lg border border-primary/40 bg-primary/5 p-3">
                <Label htmlFor="prov-key" className="font-semibold">
                  {editing
                    ? "Rotate / Ganti API Key (Opsional)"
                    : "Tempel API Key Provider"}
                </Label>
                <Input
                  id="prov-key"
                  type="password"
                  autoComplete="off"
                  autoFocus={!editing}
                  value={form.api_key}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, api_key: e.target.value }))
                  }
                  placeholder={
                    editing
                      ? "Biarkan kosong untuk mempertahankan key tersimpan"
                      : (activePreset?.api_key_placeholder ?? "sk-...")
                  }
                />
              </div>
            )}

            <div className="grid gap-4 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label htmlFor="prov-name">Nama Tampilan</Label>
                <Input
                  id="prov-name"
                  value={form.name}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, name: e.target.value }))
                  }
                  placeholder="OpenAI Production"
                  required
                />
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="prov-slug">Slug Unik</Label>
                <Input
                  id="prov-slug"
                  value={form.slug}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, slug: e.target.value }))
                  }
                  placeholder="openai"
                  disabled={editing !== null}
                  required
                />
              </div>
            </div>

            <div className="grid gap-4 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label>Adapter Type</Label>
                <Select
                  value={form.provider_type}
                  onValueChange={(val) =>
                    setForm((f) => ({
                      ...f,
                      provider_type: val as ProviderType,
                    }))
                  }
                  disabled={editing !== null}
                >
                  <SelectTrigger>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="openai">OpenAI</SelectItem>
                    <SelectItem value="anthropic">Anthropic</SelectItem>
                    <SelectItem value="gemini">Google Gemini</SelectItem>
                    <SelectItem value="openai_compatible">
                      OpenAI-Compatible
                    </SelectItem>
                  </SelectContent>
                </Select>
              </div>

              <div className="space-y-1.5">
                <Label>Mode Autentikasi</Label>
                <Select
                  value={form.auth_type}
                  onValueChange={(val) =>
                    setForm((f) => ({
                      ...f,
                      auth_type: val as "bearer" | "api_key_header" | "none",
                    }))
                  }
                  disabled={editing !== null}
                >
                  <SelectTrigger>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="bearer">Bearer Token</SelectItem>
                    <SelectItem value="api_key_header">
                      API Key Header
                    </SelectItem>
                    {form.provider_type === "openai_compatible" && (
                      <SelectItem value="none">
                        None (Ollama / Lokal Tanpa Key)
                      </SelectItem>
                    )}
                  </SelectContent>
                </Select>
              </div>
            </div>

            <div className="grid gap-4 sm:grid-cols-3">
              <div className="space-y-1.5 sm:col-span-2">
                <Label htmlFor="prov-url">Base URL (SSRF-Validated)</Label>
                <Input
                  id="prov-url"
                  value={form.base_url}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, base_url: e.target.value }))
                  }
                  placeholder="https://api.openai.com/v1"
                />
              </div>
              <div className="space-y-1.5">
                <Label htmlFor="prov-timeout">Timeout (ms)</Label>
                <Input
                  id="prov-timeout"
                  type="number"
                  min={100}
                  max={300000}
                  value={form.timeout_ms}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, timeout_ms: e.target.value }))
                  }
                />
              </div>
            </div>

            {!editing && canTest && (
              <label className="flex items-center gap-2 text-xs text-muted-foreground">
                <input
                  type="checkbox"
                  checked={form.auto_test}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, auto_test: e.target.checked }))
                  }
                  className="h-3.5 w-3.5 accent-primary"
                />
                <span>Langsung uji koneksi otomatis setelah disimpan</span>
              </label>
            )}

            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setDialogOpen(false)}
              >
                Batal
              </Button>
              <Button type="submit" disabled={saveMutation.isPending}>
                <Zap className="h-4 w-4" />
                {saveMutation.isPending
                  ? "Menyimpan..."
                  : editing
                    ? "Simpan Perubahan"
                    : form.auto_test
                      ? "Simpan & Test Koneksi"
                      : "Simpan Provider"}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
