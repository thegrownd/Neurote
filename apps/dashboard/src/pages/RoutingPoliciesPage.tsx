import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { AlertCircle, GitBranch, Pencil, Plus, Sparkles } from "lucide-react";
import {
  ApiRequestError,
  createRoutingPolicy,
  listModels,
  listProjects,
  listProviders,
  listRoutingPolicies,
  updateRoutingPolicy,
  type RoutingPolicyRulePayload,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import {
  ROUTING_POLICY_TEMPLATES,
  type RoutingPolicyTemplate,
} from "@/lib/presets";
import type { RoutingPolicyView, RoutingStrategy } from "@/lib/schemas";
import { VisualRuleBuilder } from "@/components/routing/VisualRuleBuilder";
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

const STRATEGIES: { value: RoutingStrategy; label: string }[] = [
  { value: "direct", label: "Direct (Exact Model)" },
  { value: "priority", label: "Priority (Ordered Providers)" },
  { value: "lowest_cost", label: "Lowest Cost" },
  { value: "lowest_latency", label: "Lowest Latency (EWMA)" },
  { value: "weighted", label: "Weighted Distribution" },
  { value: "round_robin", label: "Round Robin" },
  { value: "availability_first", label: "Availability First" },
  { value: "capability_match", label: "Capability Match" },
];

interface PolicyFormState {
  project_id: string;
  name: string;
  strategy: RoutingStrategy;
  fallback_enabled: boolean;
  status: "active" | "disabled";
  rules: RoutingPolicyRulePayload[];
}

const DEFAULT_FORM: PolicyFormState = {
  project_id: "",
  name: "",
  strategy: "lowest_cost",
  fallback_enabled: true,
  status: "active",
  rules: [],
};

export function RoutingPoliciesPage() {
  const { hasPermission } = useAuth();
  const queryClient = useQueryClient();
  const canWrite = hasPermission("routing_policies:write");

  const { data: policies = [], isLoading, error } = useQuery({
    queryKey: ["admin", "routing-policies"],
    queryFn: listRoutingPolicies,
  });

  const { data: projects = [] } = useQuery({
    queryKey: ["admin", "projects"],
    queryFn: listProjects,
  });

  const { data: providers = [] } = useQuery({
    queryKey: ["admin", "providers"],
    queryFn: listProviders,
  });

  const { data: models = [] } = useQuery({
    queryKey: ["admin", "models"],
    queryFn: listModels,
  });

  const [dialogOpen, setDialogOpen] = useState(false);
  const [editing, setEditing] = useState<RoutingPolicyView | null>(null);
  const [form, setForm] = useState<PolicyFormState>(DEFAULT_FORM);
  const [formError, setFormError] = useState<string | null>(null);

  const saveMutation = useMutation({
    mutationFn: async () => {
      if (editing) {
        return updateRoutingPolicy(editing.id, {
          name: form.name.trim(),
          strategy: form.strategy,
          fallback_enabled: form.fallback_enabled,
          status: form.status,
          rules: form.rules,
        });
      }

      return createRoutingPolicy({
        project_id: form.project_id || undefined,
        name: form.name.trim(),
        strategy: form.strategy,
        fallback_enabled: form.fallback_enabled,
        status: form.status,
        rules: form.rules,
      });
    },
    onSuccess: async () => {
      await queryClient.invalidateQueries({
        queryKey: ["admin", "routing-policies"],
      });
      setDialogOpen(false);
      setEditing(null);
      setForm(DEFAULT_FORM);
      setFormError(null);
    },
    onError: (err) => {
      setFormError(
        err instanceof ApiRequestError
          ? err.message
          : "Gagal menyimpan kebijakan routing.",
      );
    },
  });

  const openFromTemplate = (tpl?: RoutingPolicyTemplate) => {
    setEditing(null);
    setFormError(null);
    const activeSlugs = providers
      .filter((p) => p.status === "active")
      .map((p) => p.slug);

    const starterRules: RoutingPolicyRulePayload[] = [];
    if (tpl?.strategy === "priority" && activeSlugs.length > 0) {
      starterRules.push({
        priority: 10,
        rule_type: "provider_priority",
        conditions: {},
        actions: { providers: activeSlugs },
        enabled: true,
      });
    } else if (tpl?.strategy === "weighted" && activeSlugs.length > 0) {
      const weights: Record<string, number> = {};
      activeSlugs.forEach((slug, i) => {
        weights[slug] = i === 0 ? 70 : 30;
      });
      starterRules.push({
        priority: 10,
        rule_type: "provider_weight",
        conditions: {},
        actions: { weights },
        enabled: true,
      });
    }

    setForm({
      project_id: projects[0]?.id ?? "",
      name: tpl?.default_name ?? "",
      strategy: tpl?.strategy ?? "lowest_cost",
      fallback_enabled: tpl?.fallback_enabled ?? true,
      status: "active",
      rules: starterRules,
    });
    setDialogOpen(true);
  };

  const openEdit = (policy: RoutingPolicyView) => {
    setEditing(policy);
    setFormError(null);
    setForm({
      project_id: policy.project_id,
      name: policy.name,
      strategy: policy.strategy,
      fallback_enabled: policy.fallback_enabled,
      status: policy.status,
      rules: policy.rules.map((r) => ({
        priority: r.priority,
        rule_type: r.rule_type,
        conditions: r.conditions,
        actions: r.actions,
        enabled: r.enabled,
      })),
    });
    setDialogOpen(true);
  };

  const handleSubmit = (event: React.FormEvent) => {
    event.preventDefault();
    setFormError(null);
    if (!form.name.trim()) {
      setFormError("Nama kebijakan routing wajib diisi.");
      return;
    }
    saveMutation.mutate();
  };

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            Routing Policies
          </h1>
          <p className="text-sm text-muted-foreground">
            Atur strategi routing, prioritas provider, bobot traffic, dan
            fallback eksplisit secara visual — tanpa menulis JSON manual.
          </p>
        </div>
        {canWrite && (
          <Button onClick={() => openFromTemplate()}>
            <Plus className="h-4 w-4" />
            Buat Policy Baru
          </Button>
        )}
      </div>

      {/* 1-Click Routing Templates */}
      {canWrite && (
        <Card className="border-primary/25">
          <CardHeader className="pb-3">
            <CardTitle className="flex items-center gap-2 text-base">
              <Sparkles className="h-4 w-4 text-primary" />
              Template Routing Siap Pakai (1 Klik)
            </CardTitle>
            <CardDescription>
              Klik salah satu pola routing populer di bawah untuk langsung
              membuka editor visual yang sudah terisi otomatis.
            </CardDescription>
          </CardHeader>
          <CardContent>
            <div className="grid gap-3 sm:grid-cols-2 lg:grid-cols-5">
              {ROUTING_POLICY_TEMPLATES.map((tpl) => (
                <button
                  key={tpl.id}
                  type="button"
                  onClick={() => openFromTemplate(tpl)}
                  className="flex flex-col justify-between rounded-lg border border-border/70 bg-muted/20 p-3 text-left transition-all hover:border-primary/60 hover:bg-primary/5"
                >
                  <div>
                    <div className="text-xs font-semibold text-foreground">
                      {tpl.label}
                    </div>
                    <p className="mt-1 text-[11px] leading-relaxed text-muted-foreground">
                      {tpl.description}
                    </p>
                  </div>
                  <Badge variant="outline" className="mt-2.5 w-fit font-mono text-[10px]">
                    {tpl.strategy}
                  </Badge>
                </button>
              ))}
            </div>
          </CardContent>
        </Card>
      )}

      {error && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Gagal memuat routing policies</AlertTitle>
          <AlertDescription>
            {error instanceof Error ? error.message : "Unknown error."}
          </AlertDescription>
        </Alert>
      )}

      <Card>
        <CardHeader>
          <CardTitle className="flex items-center gap-2 text-base">
            <GitBranch className="h-4 w-4 text-primary" />
            Kebijakan Routing ({policies.length})
          </CardTitle>
          <CardDescription>
            Aktifkan per request via header{" "}
            <code className="font-mono text-xs">X-Neuroute-Policy</code> atau
            tetapkan sebagai default global di menu Settings.
          </CardDescription>
        </CardHeader>
        <CardContent>
          {isLoading ? (
            <Skeleton className="h-40 w-full" />
          ) : policies.length === 0 ? (
            <p className="py-10 text-center text-sm text-muted-foreground">
              Belum ada routing policy. Pilih salah satu template 1-klik di atas
              untuk membuatnya dalam hitungan detik.
            </p>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Policy Name</TableHead>
                  <TableHead>Strategy</TableHead>
                  <TableHead>Fallback</TableHead>
                  <TableHead>Rules</TableHead>
                  <TableHead>Version</TableHead>
                  <TableHead>Status</TableHead>
                  {canWrite && (
                    <TableHead className="text-right">Edit</TableHead>
                  )}
                </TableRow>
              </TableHeader>
              <TableBody>
                {policies.map((p) => (
                  <TableRow key={p.id}>
                    <TableCell>
                      <div className="font-medium">{p.name}</div>
                      <div className="font-mono text-xs text-muted-foreground">
                        {p.id.slice(0, 8)}…
                      </div>
                    </TableCell>
                    <TableCell>
                      <Badge variant="info">{p.strategy}</Badge>
                    </TableCell>
                    <TableCell>
                      <Badge
                        variant={p.fallback_enabled ? "success" : "outline"}
                      >
                        {p.fallback_enabled ? "Allowed" : "Disabled"}
                      </Badge>
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {p.rules.length === 0
                        ? "Default"
                        : p.rules.map((r) => r.rule_type).join(", ")}
                    </TableCell>
                    <TableCell className="font-mono text-xs">
                      v{p.version}
                    </TableCell>
                    <TableCell>
                      <Badge
                        variant={p.status === "active" ? "success" : "outline"}
                      >
                        {p.status}
                      </Badge>
                    </TableCell>
                    {canWrite && (
                      <TableCell className="text-right">
                        <Button
                          size="sm"
                          variant="ghost"
                          onClick={() => openEdit(p)}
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

      <Dialog open={dialogOpen} onOpenChange={setDialogOpen}>
        <DialogContent className="max-h-[90vh] max-w-2xl overflow-y-auto">
          <DialogHeader>
            <DialogTitle>
              {editing ? `Edit Policy: ${editing.name}` : "Buat Routing Policy"}
            </DialogTitle>
            <DialogDescription>
              Konfigurasikan strategi &amp; aturan secara visual. Semua aturan
              dievaluasi deterministik di backend.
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
                <Label htmlFor="pol-name">Nama Policy</Label>
                <Input
                  id="pol-name"
                  value={form.name}
                  onChange={(e) =>
                    setForm((f) => ({ ...f, name: e.target.value }))
                  }
                  placeholder="hemat-biaya-utama"
                  required
                />
              </div>

              {!editing && projects.length > 0 && (
                <div className="space-y-1.5">
                  <Label>Project</Label>
                  <Select
                    value={form.project_id}
                    onValueChange={(val) =>
                      setForm((f) => ({ ...f, project_id: val }))
                    }
                  >
                    <SelectTrigger>
                      <SelectValue placeholder="Default project" />
                    </SelectTrigger>
                    <SelectContent>
                      {projects.map((proj) => (
                        <SelectItem key={proj.id} value={proj.id}>
                          {proj.name}
                        </SelectItem>
                      ))}
                    </SelectContent>
                  </Select>
                </div>
              )}
            </div>

            <div className="grid gap-4 sm:grid-cols-2">
              <div className="space-y-1.5">
                <Label>Strategi Routing</Label>
                <Select
                  value={form.strategy}
                  onValueChange={(val) =>
                    setForm((f) => ({ ...f, strategy: val as RoutingStrategy }))
                  }
                >
                  <SelectTrigger>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    {STRATEGIES.map((s) => (
                      <SelectItem key={s.value} value={s.value}>
                        {s.label}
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
                      status: val as "active" | "disabled",
                    }))
                  }
                >
                  <SelectTrigger>
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="active">Active</SelectItem>
                    <SelectItem value="disabled">Disabled</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </div>

            <div className="flex items-center justify-between rounded-md border border-border/70 p-3">
              <div>
                <Label className="text-sm">Izinkan Fallback Eksplisit</Label>
                <p className="text-xs text-muted-foreground">
                  Pindah ke kandidat/model cadangan yang dikonfigurasi bila
                  provider utama gagal (anti silent substitution).
                </p>
              </div>
              <Switch
                checked={form.fallback_enabled}
                onCheckedChange={(checked) =>
                  setForm((f) => ({ ...f, fallback_enabled: checked }))
                }
              />
            </div>

            <VisualRuleBuilder
              strategy={form.strategy}
              providers={providers}
              models={models}
              rules={form.rules}
              onChange={(nextRules) => setForm((f) => ({ ...f, rules: nextRules }))}
            />

            <DialogFooter>
              <Button
                type="button"
                variant="outline"
                onClick={() => setDialogOpen(false)}
              >
                Batal
              </Button>
              <Button type="submit" disabled={saveMutation.isPending}>
                {saveMutation.isPending ? "Menyimpan..." : "Simpan Policy"}
              </Button>
            </DialogFooter>
          </form>
        </DialogContent>
      </Dialog>
    </div>
  );
}
