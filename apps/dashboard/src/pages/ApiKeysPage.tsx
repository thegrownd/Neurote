import React, { useMemo, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  AlertCircle,
  Ban,
  Check,
  Code2,
  Copy,
  KeyRound,
  Plus,
  ShieldAlert,
} from "lucide-react";
import {
  ApiRequestError,
  createApiKey,
  fetchRuntimeSettings,
  listApiKeys,
  listModels,
  listProjects,
  listRoutingPolicies,
  revokeApiKey,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import type { CreatedApiKeyResponse } from "@/lib/schemas";
import { formatTimestamp } from "@/lib/utils";
import { IntegrationSnippets } from "@/components/IntegrationSnippets";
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
import { Switch } from "@/components/ui/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

type ExpiryPreset = "never" | "7d" | "30d" | "90d" | "custom";

export function ApiKeysPage() {
  const { hasPermission } = useAuth();
  const queryClient = useQueryClient();
  const canWrite = hasPermission("api_keys:write");

  const { data: keys = [], isLoading, error } = useQuery({
    queryKey: ["admin", "api-keys"],
    queryFn: () => listApiKeys(true),
  });

  const { data: projects = [] } = useQuery({
    queryKey: ["admin", "projects"],
    queryFn: listProjects,
  });

  const { data: models = [] } = useQuery({
    queryKey: ["admin", "models"],
    queryFn: listModels,
    enabled: hasPermission("models:read"),
  });

  const { data: policies = [] } = useQuery({
    queryKey: ["admin", "routing-policies"],
    queryFn: listRoutingPolicies,
    enabled: hasPermission("routing_policies:read"),
  });

  const { data: runtimeSettings } = useQuery({
    queryKey: ["admin", "settings"],
    queryFn: fetchRuntimeSettings,
    enabled: hasPermission("settings:read"),
  });

  const [createOpen, setCreateOpen] = useState(false);
  const [snippetsOpen, setSnippetsOpen] = useState(false);
  const [name, setName] = useState("");
  const [projectId, setProjectId] = useState("");
  const [scopeChat, setScopeChat] = useState(true);
  const [scopeModels, setScopeModels] = useState(true);
  const [selectedModels, setSelectedModels] = useState<string[]>([]);
  const [selectedPolicy, setSelectedPolicy] = useState("");
  const [rpmLimit, setRpmLimit] = useState("");
  const [expiryPreset, setExpiryPreset] = useState<ExpiryPreset>("never");
  const [expiresAtLocal, setExpiresAtLocal] = useState("");
  const [formError, setFormError] = useState<string | null>(null);
  const [bannerError, setBannerError] = useState<string | null>(null);

  // Raw Virtual API Key held strictly in component memory for ONE-TIME display upon creation.
  const [onceOnlyKey, setOnceOnlyKey] = useState<CreatedApiKeyResponse | null>(
    null,
  );
  const [copied, setCopied] = useState(false);

  const uniqueModelIds = useMemo(
    () => Array.from(new Set(models.map((m) => m.model_identifier))).sort(),
    [models],
  );

  const resolveExpiresAtIso = (): string | undefined => {
    if (expiryPreset === "never") return undefined;
    if (expiryPreset === "custom") {
      return expiresAtLocal ? new Date(expiresAtLocal).toISOString() : undefined;
    }
    const days = expiryPreset === "7d" ? 7 : expiryPreset === "30d" ? 30 : 90;
    return new Date(Date.now() + days * 24 * 60 * 60 * 1000).toISOString();
  };

  const createMutation = useMutation({
    mutationFn: async () => {
      const scopes: string[] = [];
      if (scopeChat) scopes.push("chat:completions");
      if (scopeModels) scopes.push("models:read");
      for (const m of selectedModels) {
        scopes.push(`model:${m}`);
      }
      if (selectedPolicy) {
        scopes.push(`policy:${selectedPolicy}`);
      }
      if (rpmLimit.trim()) {
        scopes.push(`rpm:${rpmLimit.trim()}`);
      }

      return createApiKey({
        project_id: projectId || undefined,
        name: name.trim(),
        scopes,
        expires_at: resolveExpiresAtIso(),
      });
    },
    onSuccess: async (created) => {
      setOnceOnlyKey(created);
      setCopied(false);
      setCreateOpen(false);
      setName("");
      setSelectedModels([]);
      setSelectedPolicy("");
      setRpmLimit("");
      setExpiryPreset("never");
      setExpiresAtLocal("");
      setFormError(null);
      await queryClient.invalidateQueries({ queryKey: ["admin", "api-keys"] });
    },
    onError: (err) => {
      setFormError(
        err instanceof ApiRequestError
          ? err.message
          : "Gagal menerbitkan Virtual API key.",
      );
    },
  });

  const revokeMutation = useMutation({
    mutationFn: (id: string) => revokeApiKey(id),
    onSuccess: async () => {
      setBannerError(null);
      await queryClient.invalidateQueries({ queryKey: ["admin", "api-keys"] });
    },
    onError: (err) => {
      setBannerError(
        err instanceof ApiRequestError ? err.message : "Gagal mencabut API key.",
      );
    },
  });

  const toggleModelChip = (modelId: string) => {
    setSelectedModels((prev) =>
      prev.includes(modelId)
        ? prev.filter((m) => m !== modelId)
        : [...prev, modelId],
    );
  };

  const handleCreateSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    setFormError(null);

    if (!name.trim()) {
      setFormError("Nama Virtual API Key wajib diisi.");
      return;
    }
    if (!scopeChat && !scopeModels) {
      setFormError("Aktifkan minimal satu izin (Chat Completions atau Models Read).");
      return;
    }
    if (rpmLimit.trim() && (!/^\d+$/.test(rpmLimit.trim()) || Number(rpmLimit) < 1)) {
      setFormError("Batas RPM harus berupa angka bulat positif.");
      return;
    }
    createMutation.mutate();
  };

  const copyRawKey = async () => {
    if (!onceOnlyKey) return;
    try {
      await navigator.clipboard.writeText(onceOnlyKey.key);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            Virtual API Keys
          </h1>
          <p className="text-sm text-muted-foreground">
            Terbitkan kunci aplikasi yang aman (disimpan hash-only) dan langsung
            salin potongan kode integrasi siap tempel.
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" onClick={() => setSnippetsOpen(true)}>
            <Code2 className="h-4 w-4" />
            Kode Integrasi
          </Button>
          {canWrite && (
            <Button
              onClick={() => {
                setProjectId(projects[0]?.id ?? "");
                setFormError(null);
                setCreateOpen(true);
              }}
            >
              <Plus className="h-4 w-4" />
              Buat Virtual API Key
            </Button>
          )}
        </div>
      </div>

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
          <AlertTitle>Gagal memuat API keys</AlertTitle>
          <AlertDescription>
            {error instanceof Error ? error.message : "Unknown error."}
          </AlertDescription>
        </Alert>
      )}

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2 text-base">
            <KeyRound className="h-4 w-4 text-primary" />
            Kunci Diterbitkan ({keys.length})
          </CardTitle>
          <CardDescription>
            Raw key hanya tampil satu kali saat dibuat (NFR-SEC-003). Hanya
            prefix &amp; metadata scope yang disimpan dan ditampilkan di sini.
          </CardDescription>
        </CardHeader>
        <CardContent>
          {isLoading ? (
            <Skeleton className="h-40 w-full" />
          ) : keys.length === 0 ? (
            <p className="py-10 text-center text-sm text-muted-foreground">
              Belum ada Virtual API key. Klik{" "}
              <strong>Buat Virtual API Key</strong> untuk mendapatkan key &amp;
              kode siap tempel ke aplikasi Anda.
            </p>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Name</TableHead>
                  <TableHead>Prefix</TableHead>
                  <TableHead>Scopes</TableHead>
                  <TableHead>Status</TableHead>
                  <TableHead>Expires</TableHead>
                  <TableHead>Last Used</TableHead>
                  {canWrite && (
                    <TableHead className="text-right">Action</TableHead>
                  )}
                </TableRow>
              </TableHeader>
              <TableBody>
                {keys.map((k) => (
                  <TableRow key={k.id}>
                    <TableCell className="font-medium">{k.name}</TableCell>
                    <TableCell className="font-mono text-xs">
                      {k.key_prefix}…
                    </TableCell>
                    <TableCell>
                      <div className="flex flex-wrap gap-1">
                        {k.scopes.map((s) => (
                          <Badge key={s} variant="secondary" className="text-[10px]">
                            {s}
                          </Badge>
                        ))}
                      </div>
                    </TableCell>
                    <TableCell>
                      {k.revoked_at ? (
                        <Badge variant="destructive">Revoked</Badge>
                      ) : k.active ? (
                        <Badge variant="success">Active</Badge>
                      ) : (
                        <Badge variant="warning">Expired</Badge>
                      )}
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {k.expires_at ? formatTimestamp(k.expires_at) : "Never"}
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {formatTimestamp(k.last_used_at)}
                    </TableCell>
                    {canWrite && (
                      <TableCell className="text-right">
                        {!k.revoked_at && (
                          <Button
                            size="sm"
                            variant="ghost"
                            className="text-destructive hover:text-destructive"
                            onClick={() => revokeMutation.mutate(k.id)}
                            disabled={revokeMutation.isPending}
                          >
                            <Ban className="h-3.5 w-3.5" />
                            Revoke
                          </Button>
                        )}
                      </TableCell>
                    )}
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>

      {/* Create Key Dialog (Visual Chips & Presets) */}
      <Dialog open={createOpen} onOpenChange={setCreateOpen}>
        <DialogContent className="max-h-[90vh] max-w-xl overflow-y-auto">
          <DialogHeader>
            <DialogTitle>Buat Virtual API Key Baru</DialogTitle>
            <DialogDescription>
              Pilih izin, model, dan masa berlaku lewat tombol visual tanpa
              mengetik format scope manual.
            </DialogDescription>
          </DialogHeader>
          <form onSubmit={handleCreateSubmit} className="space-y-4">
            {formError && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertDescription>{formError}</AlertDescription>
              </Alert>
            )}

            <div className="grid gap-4 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label htmlFor="key-name">Nama Kunci</Label>
                <Input
                  id="key-name"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="Aplikasi Chatbot Web"
                  required
                />
              </div>

              {projects.length > 0 && (
                <div className="space-y-1.5">
                  <Label>Project</Label>
                  <Select value={projectId} onValueChange={setProjectId}>
                    <SelectTrigger>
                      <SelectValue placeholder="Default project" />
                    </SelectTrigger>
                    <SelectContent>
                      {projects.map((p) => (
                        <SelectItem key={p.id} value={p.id}>
                          {p.name}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
              )}
            </div>

            <div className="space-y-2 rounded-md border border-border/70 p-3">
              <div className="flex items-center justify-between">
                <Label>Akses Chat Completions (/v1/chat/completions)</Label>
                <Switch checked={scopeChat} onCheckedChange={setScopeChat} />
              </div>
              <div className="flex items-center justify-between">
                <Label>Akses Daftar Model (/v1/models)</Label>
                <Switch
                  checked={scopeModels}
                  onCheckedChange={setScopeModels}
                />
              </div>
            </div>

            {/* Visual Model Picker Chips */}
            <div className="space-y-2">
              <Label>Batasi Model (Opsional — kosong = semua model aktif)</Label>
              {uniqueModelIds.length === 0 ? (
                <p className="text-xs text-muted-foreground">
                  Semua model aktif akan diizinkan.
                </p>
              ) : (
                <div className="flex flex-wrap gap-1.5 rounded-md border border-border/70 bg-muted/20 p-2.5">
                  {uniqueModelIds.map((modelId) => {
                    const active = selectedModels.includes(modelId);
                    return (
                      <button
                        key={modelId}
                        type="button"
                        onClick={() => toggleModelChip(modelId)}
                        className={`rounded-md border px-2 py-1 font-mono text-xs transition-colors ${
                          active
                            ? "border-primary bg-primary/20 text-primary"
                            : "border-border bg-background/70 text-muted-foreground hover:text-foreground"
                        }`}
                      >
                        {active ? "✓ " : "+ "}
                        {modelId}
                      </button>
                    );
                  })}
                </div>
              )}
            </div>

            <div className="grid gap-4 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label>Default Routing Policy (Opsional)</Label>
                <select
                  className="h-9 w-full rounded-md border border-input bg-background px-2.5 text-xs"
                  value={selectedPolicy}
                  onChange={(e) => setSelectedPolicy(e.target.value)}
                >
                  <option value="">Ikuti default gateway</option>
                  {policies
                    .filter((p) => p.status === "active")
                    .map((p) => (
                      <option key={p.id} value={p.name}>
                        {p.name} ({p.strategy})
                      </option>
                    ))}
                </select>
              </div>

              <div className="space-y-1.5">
                <Label htmlFor="key-rpm">Batas RPM Khusus (Opsional)</Label>
                <Input
                  id="key-rpm"
                  type="number"
                  min={1}
                  value={rpmLimit}
                  onChange={(e) => setRpmLimit(e.target.value)}
                  placeholder={`Default: ${runtimeSettings?.default_api_key_rpm ?? 60} RPM`}
                />
              </div>
            </div>

            <div className="space-y-2">
              <Label>Masa Berlaku Kunci</Label>
              <div className="flex flex-wrap gap-1.5">
                {(
                  [
                    ["never", "Tidak Kedaluwarsa"],
                    ["7d", "7 Hari"],
                    ["30d", "30 Hari"],
                    ["90d", "90 Hari"],
                    ["custom", "Tanggal Kustom"],
                  ] as const
                ).map(([val, label]) => (
                  <Button
                    key={val}
                    type="button"
                    size="sm"
                    variant={expiryPreset === val ? "default" : "outline"}
                    className="h-7 text-xs"
                    onClick={() => setExpiryPreset(val)}
                  >
                    {label}
                  </Button>
                ))}
              </div>
              {expiryPreset === "custom" && (
                <Input
                  type="datetime-local"
                  value={expiresAtLocal}
                  onChange={(e) => setExpiresAtLocal(e.target.value)}
                />
              )}
            </div>

            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setCreateOpen(false)}
              >
                Batal
              </Button>
              <Button type="submit" disabled={createMutation.isPending}>
                {createMutation.isPending ? "Membuat..." : "Terbitkan Kunci"}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>

      {/* One-Time Key Reveal + Ready-to-Paste Integration Snippets */}
      <Dialog
        open={onceOnlyKey !== null}
        onOpenChange={(open) => {
          if (!open) setOnceOnlyKey(null);
        }}
      >
        <DialogContent className="max-h-[90vh] max-w-2xl overflow-y-auto">
          <DialogHeader>
            <DialogTitle className="flex items-center gap-2">
              <ShieldAlert className="h-5 w-5 text-amber-400" />
              Salin Virtual API Key &amp; Kode Siap Tempel
            </DialogTitle>
            <DialogDescription>
              Demi keamanan (hash-only), raw key ini hanya muncul{" "}
              <strong>satu kali</strong>. Salin sekarang atau langsung tempel
              potongan kode di bawah ke aplikasi Anda!
            </DialogDescription>
          </DialogHeader>

          {onceOnlyKey && (
            <div className="space-y-4">
              <div className="flex items-center gap-2 rounded-md border border-amber-500/40 bg-amber-500/10 p-3">
                <code className="flex-1 break-all font-mono text-xs text-amber-200">
                  {onceOnlyKey.key}
                </code>
                <Button size="sm" variant="secondary" onClick={copyRawKey}>
                  {copied ? (
                    <Check className="h-4 w-4 text-emerald-400" />
                  ) : (
                    <Copy className="h-4 w-4" />
                  )}
                  {copied ? "Tersalin" : "Salin Key"}
                </Button>
              </div>

              <IntegrationSnippets
                baseUrl={runtimeSettings?.public_base_url}
                apiKey={onceOnlyKey.key}
                models={models}
                policies={policies}
              />
            </div>
          )}

          <DialogFooter>
            <Button onClick={() => setOnceOnlyKey(null)}>
              Selesai — Sudah Saya Simpan
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* General Integration Snippets Dialog */}
      <Dialog open={snippetsOpen} onOpenChange={setSnippetsOpen}>
        <DialogContent className="max-h-[90vh] max-w-2xl overflow-y-auto">
          <DialogHeader>
            <DialogTitle>Kode Integrasi Aplikasi (Siap Tempel)</DialogTitle>
            <DialogDescription>
              Ganti placeholder API key dengan Virtual API Key Anda — semua SDK
              OpenAI langsung terhubung ke NEUROUTE.
            </DialogDescription>
          </DialogHeader>
          <IntegrationSnippets
            baseUrl={runtimeSettings?.public_base_url}
            models={models}
            policies={policies}
          />
          <DialogFooter>
            <Button variant="outline" onClick={() => setSnippetsOpen(false)}>
              Tutup
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
