import React, { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  AlertCircle,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Code2,
  Copy,
  Cpu,
  FileEdit,
  FileText,
  FolderOpen,
  History,
  Laptop,
  Loader2,
  MessageSquare,
  Plus,
  Search,
  Send,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  Square,
  Terminal,
  Trash2,
  XCircle,
} from "lucide-react";
import {
  fetchRuntimeSettings,
  listModels,
  listProviders,
  listRoutingPolicies,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import {
  useChatSession,
  type ToolStepTrace,
} from "@/lib/chat-context";
import { useUiPreferences } from "@/lib/ui-preferences";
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
import { Switch } from "@/components/ui/switch";
import { Textarea } from "@/components/ui/textarea";

const QUICK_AGENT_PROMPTS = [
  "Cek spek laptop saya dan lihat isi folder kerja saat ini",
  "Buatkan file catatan-neuroute.txt berisi ringkasan isi folder kerja ini",
  "Jalankan perintah terminal untuk cek tanggal dan versi sistem operasi",
];

function toolDisplayMeta(toolName: string): {
  label: string;
  Icon: React.ComponentType<{ className?: string }>;
} {
  switch (toolName) {
    case "system_info":
      return { label: "Info Sistem", Icon: Laptop };
    case "list_dir":
      return { label: "Lihat Folder", Icon: FolderOpen };
    case "read_file":
      return { label: "Baca File", Icon: FileText };
    case "search_files":
      return { label: "Cari Teks", Icon: Search };
    case "write_file":
      return { label: "Tulis File", Icon: FileEdit };
    case "edit_file":
      return { label: "Edit File", Icon: FileEdit };
    case "run_command":
      return { label: "Terminal", Icon: Terminal };
    default:
      return { label: toolName, Icon: Terminal };
  }
}

function riskLabel(risk: string): string {
  switch (risk) {
    case "run_command":
      return "Perintah Terminal";
    case "write_file":
      return "Ubah / Buat File";
    case "sensitive_read":
      return "File Sensitif";
    default:
      return "Baca Aman";
  }
}

function formatShortTime(iso: string): string {
  try {
    const d = new Date(iso);
    return d.toLocaleTimeString("id-ID", {
      hour: "2-digit",
      minute: "2-digit",
    });
  } catch {
    return "";
  }
}

function ToolStepCard({ step }: { step: ToolStepTrace }) {
  const [expanded, setExpanded] = useState(false);
  const { label, Icon } = toolDisplayMeta(step.toolName);
  const hasOutput = Boolean(step.outputPreview?.trim() || step.details?.trim());

  return (
    <div className="rounded-md border border-border/70 bg-background/70 text-xs">
      <button
        type="button"
        onClick={() => hasOutput && setExpanded((p) => !p)}
        className="flex w-full items-center gap-2 px-2.5 py-1.5 text-left hover:bg-muted/40"
      >
        {hasOutput ? (
          expanded ? (
            <ChevronDown className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
          ) : (
            <ChevronRight className="h-3.5 w-3.5 shrink-0 text-muted-foreground" />
          )
        ) : (
          <span className="w-3.5 shrink-0" />
        )}
        <Icon className="h-3.5 w-3.5 shrink-0 text-primary" />
        <span className="font-medium text-foreground">{label}</span>
        <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-muted-foreground">
          {step.details && step.toolName === "run_command"
            ? step.details
            : step.summary}
        </span>
        {step.status === "running" && (
          <Badge variant="info" className="gap-1 text-[10px]">
            <Loader2 className="h-2.5 w-2.5 animate-spin" />
            Jalan
          </Badge>
        )}
        {step.status === "done" && (
          <Badge variant="success" className="gap-1 text-[10px]">
            <CheckCircle2 className="h-2.5 w-2.5" />
            Selesai
          </Badge>
        )}
        {step.status === "denied" && (
          <Badge variant="warning" className="gap-1 text-[10px]">
            <XCircle className="h-2.5 w-2.5" />
            Ditolak
          </Badge>
        )}
        {step.status === "error" && (
          <Badge variant="destructive" className="gap-1 text-[10px]">
            <AlertCircle className="h-2.5 w-2.5" />
            Gagal
          </Badge>
        )}
      </button>
      {expanded && hasOutput && (
        <div className="border-t border-border/60 bg-muted/30 px-3 py-2 space-y-1.5">
          {step.details && (
            <div className="font-mono text-[11px] text-foreground/90 whitespace-pre-wrap break-all">
              {step.toolName === "run_command" ? `$ ${step.details}` : step.details}
            </div>
          )}
          {step.outputPreview && (
            <pre className="max-h-48 overflow-auto rounded bg-background/80 p-2 font-mono text-[11px] leading-relaxed text-muted-foreground whitespace-pre-wrap break-words">
              {step.outputPreview}
            </pre>
          )}
        </div>
      )}
    </div>
  );
}

export function PlaygroundPage() {
  const { hasPermission } = useAuth();
  const { uiMode } = useUiPreferences();
  const canUse = hasPermission("playground:use");

  const {
    threads,
    activeThreadId,
    turns,
    saveHistory,
    setSaveHistory,
    selectThread,
    createNewThread,
    deleteThread,
    clearActiveThread,
    clearAllHistory,
    selectedModel,
    setSelectedModel,
    selectedPolicy,
    setSelectedPolicy,
    systemPrompt,
    setSystemPrompt,
    temperature,
    setTemperature,
    maxTokens,
    setMaxTokens,
    streamEnabled,
    setStreamEnabled,
    allowFallback,
    setAllowFallback,
    isDesktop,
    agentEnabled,
    setAgentEnabled,
    agentStatus,
    isPickingWorkspace,
    pickWorkspaceFolder,
    setWorkspacePath,
    setApprovalMode,
    isSending,
    thinkingStatus,
    pendingApproval,
    isSubmittingApproval,
    errorInfo,
    lastMeta,
    sendMessage,
    approvePendingTool,
    stopActiveRun,
  } = useChatSession();

  const { data: providers = [], isSuccess: providersLoaded } = useQuery({
    queryKey: ["admin", "providers"],
    queryFn: listProviders,
    enabled: hasPermission("providers:read"),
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

  const activeProviderIds = useMemo(
    () =>
      new Set(providers.filter((p) => p.status === "active").map((p) => p.id)),
    [providers],
  );
  const enabledModels = useMemo(
    () =>
      models.filter(
        (m) =>
          m.status === "enabled" &&
          (!providersLoaded || activeProviderIds.has(m.provider_id)),
      ),
    [models, providersLoaded, activeProviderIds],
  );
  const uniqueModelIds = useMemo(
    () => Array.from(new Set(enabledModels.map((m) => m.model_identifier))),
    [enabledModels],
  );

  const [promptInput, setPromptInput] = useState("");
  const [snippetOpen, setSnippetOpen] = useState(false);
  const [copiedTurnId, setCopiedTurnId] = useState<string | null>(null);
  const [showHistoryPanel, setShowHistoryPanel] = useState(true);
  const [confirmClearAll, setConfirmClearAll] = useState(false);

  const chatEndRef = useRef<HTMLDivElement | null>(null);

  const activeModel = selectedModel || uniqueModelIds[0] || "";
  const activeModelSupportsStreaming = useMemo(() => {
    if (!activeModel) return true;
    const matches = enabledModels.filter(
      (m) => m.model_identifier === activeModel,
    );
    if (matches.length === 0) return false;
    return matches.some((m) => m.capabilities.streaming === "supported");
  }, [activeModel, enabledModels]);
  const effectiveStream = streamEnabled && activeModelSupportsStreaming;
  const usingLocalAgent = isDesktop && agentEnabled;

  // Smoothly keep newest messages & interactive approval cards in view
  useEffect(() => {
    chatEndRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [turns.length, pendingApproval?.approvalId, thinkingStatus?.step]);

  const handleSend = async (event?: React.FormEvent) => {
    event?.preventDefault();
    const text = promptInput.trim();
    if (!text || !activeModel || isSending) return;
    setPromptInput("");
    await sendMessage({
      text,
      model: activeModel,
      effectiveStream,
    });
  };

  if (!canUse) {
    return (
      <Alert variant="warning">
        <AlertCircle className="h-4 w-4" />
        <AlertTitle>Akses Terbatas</AlertTitle>
        <AlertDescription>
          Peran akun Anda (Viewer) bersifat read-only dan tidak memiliki izin
          menjalankan Chat AI.
        </AlertDescription>
      </Alert>
    );
  }

  return (
    <div className="space-y-5">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            {uiMode === "simple"
              ? "Chat AI & Asisten Laptop"
              : "Live Chat Playground"}
          </h1>
          <p className="text-sm text-muted-foreground">
            {isDesktop
              ? "Ngobrol dengan AI cloud maupun lokal (termasuk AI gratisan) dengan skill akses laptop aman & riwayat chat tersimpan otomatis."
              : "Uji routing, streaming SSE, dan failover secara langsung melalui pipeline produksi NEUROUTE — riwayat tetap tersimpan saat berpindah halaman."}
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button
            variant="default"
            size="sm"
            onClick={createNewThread}
            disabled={isSending}
          >
            <Plus className="h-4 w-4" />
            Chat Baru
          </Button>
          <Button
            variant={showHistoryPanel ? "secondary" : "outline"}
            size="sm"
            onClick={() => setShowHistoryPanel((v) => !v)}
          >
            <History className="h-4 w-4" />
            Riwayat ({threads.length})
          </Button>
          <Button
            variant="outline"
            size="sm"
            onClick={() => setSnippetOpen(true)}
            disabled={!activeModel}
          >
            <Code2 className="h-4 w-4" />
            Salin Kode
          </Button>
          <Button
            variant="outline"
            size="sm"
            onClick={clearActiveThread}
            disabled={turns.length === 0 || isSending}
          >
            <Trash2 className="h-4 w-4" />
            Hapus Chat Ini
          </Button>
        </div>
      </div>

      {uniqueModelIds.length === 0 && (
        <Alert variant="warning">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Belum ada model aktif</AlertTitle>
          <AlertDescription>
            Hubungkan penyedia AI di menu <strong>Pasang AI</strong> lalu
            aktifkan minimal 1 model untuk mulai menggunakan Chat AI.
          </AlertDescription>
        </Alert>
      )}

      <div className="grid gap-5 xl:grid-cols-12">
        {/* Left Column: Multi-Thread Persistent Chat History */}
        {showHistoryPanel && (
          <Card className="flex flex-col xl:col-span-3">
            <CardHeader className="border-b border-border/60 pb-3">
              <div className="flex items-center justify-between gap-2">
                <CardTitle className="flex items-center gap-2 text-sm">
                  <History className="h-4 w-4 text-primary" />
                  Riwayat Percakapan
                </CardTitle>
                <Badge variant="secondary" className="text-[10px]">
                  {threads.length}
                </Badge>
              </div>
              <CardDescription className="text-xs">
                Tidak terhapus saat pindah halaman maupun restart.
              </CardDescription>
            </CardHeader>
            <CardContent className="flex flex-1 flex-col gap-3 pt-3">
              <div className="max-h-[420px] flex-1 space-y-1.5 overflow-y-auto pr-0.5">
                {threads.length === 0 ? (
                  <p className="py-8 text-center text-xs text-muted-foreground">
                    Belum ada percakapan tersimpan. Mulai chat untuk membuat
                    riwayat pertama Anda.
                  </p>
                ) : (
                  threads.map((thread) => {
                    const isActive = thread.id === activeThreadId;
                    return (
                      <div
                        key={thread.id}
                        className={`group flex items-start gap-1.5 rounded-lg border px-2.5 py-2 transition-colors ${
                          isActive
                            ? "border-primary/50 bg-primary/10"
                            : "border-transparent bg-muted/30 hover:border-border/70 hover:bg-muted/60"
                        }`}
                      >
                        <button
                          type="button"
                          onClick={() => selectThread(thread.id)}
                          disabled={isSending && !isActive}
                          className="min-w-0 flex-1 text-left"
                        >
                          <div className="truncate text-xs font-medium text-foreground">
                            {thread.title}
                          </div>
                          <div className="mt-0.5 flex items-center gap-1.5 text-[10px] text-muted-foreground">
                            <span>{thread.turns.length} pesan</span>
                            <span>·</span>
                            <span>{formatShortTime(thread.updatedAt)}</span>
                          </div>
                        </button>
                        <button
                          type="button"
                          title="Hapus percakapan ini"
                          disabled={isSending && isActive}
                          onClick={(e) => {
                            e.stopPropagation();
                            deleteThread(thread.id);
                          }}
                          className="rounded p-1 text-muted-foreground opacity-60 hover:bg-destructive/15 hover:text-destructive group-hover:opacity-100 disabled:opacity-30"
                        >
                          <Trash2 className="h-3 w-3" />
                        </button>
                      </div>
                    );
                  })
                )}
              </div>

              <div className="space-y-2 border-t border-border/60 pt-3">
                <div className="flex items-center justify-between gap-2">
                  <Label className="text-[11px] font-normal text-muted-foreground">
                    Simpan riwayat lokal di perangkat
                  </Label>
                  <Switch
                    checked={saveHistory}
                    onCheckedChange={setSaveHistory}
                  />
                </div>
                {threads.length > 0 && (
                  <div>
                    {confirmClearAll ? (
                      <div className="flex items-center gap-1.5">
                        <Button
                          type="button"
                          variant="destructive"
                          size="sm"
                          className="h-7 flex-1 text-[11px]"
                          disabled={isSending}
                          onClick={() => {
                            void clearAllHistory();
                            setConfirmClearAll(false);
                          }}
                        >
                          Ya, Hapus Semua
                        </Button>
                        <Button
                          type="button"
                          variant="outline"
                          size="sm"
                          className="h-7 text-[11px]"
                          onClick={() => setConfirmClearAll(false)}
                        >
                          Batal
                        </Button>
                      </div>
                    ) : (
                      <Button
                        type="button"
                        variant="ghost"
                        size="sm"
                        className="h-7 w-full text-[11px] text-muted-foreground hover:text-destructive"
                        disabled={isSending}
                        onClick={() => setConfirmClearAll(true)}
                      >
                        <Trash2 className="h-3 w-3" />
                        Hapus Semua Riwayat
                      </Button>
                    )}
                  </div>
                )}
              </div>
            </CardContent>
          </Card>
        )}

        {/* Center Column: Main Chat & Desktop Local Agent Skill Bar */}
        <Card
          className={`flex flex-col ${
            showHistoryPanel ? "xl:col-span-6" : "xl:col-span-9"
          }`}
        >
          <CardHeader className="space-y-3 border-b border-border/60 pb-3">
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="space-y-1">
                <Label className="text-xs">Model AI</Label>
                <select
                  className="h-9 w-full rounded-md border border-input bg-background px-2.5 font-mono text-xs"
                  value={activeModel}
                  onChange={(e) => setSelectedModel(e.target.value)}
                >
                  {uniqueModelIds.length === 0 ? (
                    <option value="">Tidak ada model aktif</option>
                  ) : (
                    uniqueModelIds.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))
                  )}
                </select>
              </div>
              <div className="space-y-1">
                <Label className="text-xs">Routing Policy (Opsional)</Label>
                <select
                  className="h-9 w-full rounded-md border border-input bg-background px-2.5 text-xs"
                  value={selectedPolicy}
                  onChange={(e) => setSelectedPolicy(e.target.value)}
                >
                  <option value="">Default Gateway</option>
                  {policies
                    .filter((p) => p.status === "active")
                    .map((p) => (
                      <option key={p.id} value={p.name}>
                        {p.name} ({p.strategy})
                      </option>
                    ))}
                </select>
              </div>
            </div>

            {/* Desktop Local Agent Control Bar */}
            {isDesktop && (
              <div className="rounded-lg border border-primary/25 bg-primary/5 p-3 space-y-2.5">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <Laptop className="h-4 w-4 text-primary" />
                    <div>
                      <div className="flex flex-wrap items-center gap-1.5 text-xs font-semibold text-foreground">
                        <span>Akses Laptop (Skill Agen Lokal)</span>
                        {usingLocalAgent && (
                          <Badge variant="success" className="text-[10px]">
                            7 Skill Aktif
                          </Badge>
                        )}
                      </div>
                      <p className="text-[11px] text-muted-foreground">
                        Beri kemampuan terminal, baca/tulis file &amp; info
                        sistem — otomatis kompatibel dengan semua AI cloud
                        gratisan.
                      </p>
                    </div>
                  </div>
                  <Switch
                    checked={agentEnabled}
                    disabled={isSending}
                    onCheckedChange={setAgentEnabled}
                  />
                </div>

                {usingLocalAgent && agentStatus && (
                  <div className="space-y-2 border-t border-border/50 pt-2.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-[11px] font-medium text-muted-foreground">
                        Folder Kerja:
                      </span>
                      <code
                        className="min-w-0 flex-1 truncate rounded bg-background/80 px-2 py-1 font-mono text-[11px] text-foreground"
                        title={agentStatus.workspace_root}
                      >
                        {agentStatus.workspace_root}
                      </code>
                      <Button
                        type="button"
                        variant="outline"
                        size="sm"
                        className="h-7 px-2.5 text-[11px]"
                        disabled={isPickingWorkspace || isSending}
                        onClick={() => void pickWorkspaceFolder()}
                      >
                        <FolderOpen className="h-3.5 w-3.5" />
                        {isPickingWorkspace ? "Membuka..." : "Pilih Folder"}
                      </Button>
                    </div>

                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-1">
                        {agentStatus.shortcuts.map((sc) => {
                          const selected =
                            sc.path.toLowerCase() ===
                            agentStatus.workspace_root.toLowerCase();
                          return (
                            <button
                              key={sc.label}
                              type="button"
                              disabled={isSending}
                              onClick={() => void setWorkspacePath(sc.path)}
                              className={`rounded-md border px-2 py-0.5 text-[10px] transition-colors ${
                                selected
                                  ? "border-primary/60 bg-primary/15 font-medium text-primary"
                                  : "border-border/70 bg-background/60 text-muted-foreground hover:text-foreground"
                              }`}
                            >
                              {sc.label}
                            </button>
                          );
                        })}
                      </div>

                      <div className="flex items-center gap-1.5">
                        <Label className="text-[11px] text-muted-foreground">
                          Keamanan:
                        </Label>
                        <select
                          className="h-7 rounded-md border border-input bg-background px-2 text-[11px]"
                          value={agentStatus.approval_mode}
                          disabled={isSending}
                          onChange={(e) =>
                            void setApprovalMode(
                              e.target.value as
                                | "ask"
                                | "auto-read-only"
                                | "auto-all",
                            )
                          }
                        >
                          <option value="auto-read-only">
                            Baca Otomatis, Tulis/Terminal Tanya (Disarankan)
                          </option>
                          <option value="ask">
                            Selalu Tanya Sebelum Aksi (Ketat)
                          </option>
                          <option value="auto-all">
                            Otomatis di Folder Kerja (Hati-hati)
                          </option>
                        </select>
                      </div>
                    </div>

                    {agentStatus.approval_mode === "auto-all" && (
                      <div className="flex items-center gap-1.5 rounded bg-amber-500/15 px-2.5 py-1.5 text-[11px] text-amber-300">
                        <ShieldAlert className="h-3.5 w-3.5 shrink-0" />
                        <span>
                          Mode Otomatis aktif: AI bisa menjalankan terminal &amp;
                          menulis file di folder kerja tanpa konfirmasi.
                        </span>
                      </div>
                    )}
                  </div>
                )}
              </div>
            )}
          </CardHeader>

          <CardContent className="flex flex-1 flex-col gap-4 pt-4">
            {errorInfo && (
              <Alert variant="destructive">
                <AlertCircle className="h-4 w-4" />
                <AlertTitle>{errorInfo.title}</AlertTitle>
                <AlertDescription className="space-y-1.5">
                  <p>{errorInfo.message}</p>
                  {errorInfo.suggestion && (
                    <p className="text-xs opacity-90">{errorInfo.suggestion}</p>
                  )}
                  {(errorInfo.technicalCode || errorInfo.requestId) && (
                    <p className="font-mono text-[10px] opacity-75">
                      {[errorInfo.technicalCode, errorInfo.requestId]
                        .filter(Boolean)
                        .join(" · ")}
                    </p>
                  )}
                </AlertDescription>
              </Alert>
            )}

            {/* Chat Stream */}
            <div className="min-h-[340px] max-h-[500px] flex-1 space-y-3 overflow-y-auto rounded-lg border border-border/70 bg-muted/20 p-4">
              {turns.length === 0 ? (
                <div className="flex h-full min-h-[280px] flex-col items-center justify-center text-center text-muted-foreground">
                  {usingLocalAgent ? (
                    <>
                      <Laptop className="mb-2 h-8 w-8 text-primary/70" />
                      <p className="text-sm font-medium text-foreground/90">
                        Asisten Laptop NEUROUTE Siap Membantu
                      </p>
                      <p className="mt-1 max-w-md text-xs">
                        AI cloud Anda (bahkan yang gratisan) kini dilengkapi
                        skill <strong>Terminal</strong>,{" "}
                        <strong>Baca/Tulis File</strong>, dan{" "}
                        <strong>Info Sistem</strong> dengan izin keamanan
                        langsung di layar ini.
                      </p>
                      <div className="mt-4 flex flex-wrap justify-center gap-2">
                        {QUICK_AGENT_PROMPTS.map((sample) => (
                          <button
                            key={sample}
                            type="button"
                            disabled={!activeModel || isSending}
                            onClick={() => setPromptInput(sample)}
                            className="rounded-full border border-border/80 bg-background/80 px-3 py-1.5 text-[11px] text-foreground/85 transition-colors hover:border-primary/60 hover:bg-primary/10 disabled:opacity-40"
                          >
                            {sample}
                          </button>
                        ))}
                      </div>
                    </>
                  ) : (
                    <>
                      <MessageSquare className="mb-2 h-8 w-8 opacity-40" />
                      <p className="text-sm font-medium text-foreground/80">
                        Siap Mengobrol dengan AI
                      </p>
                      <p className="mt-1 max-w-sm text-xs">
                        Ketik pesan di bawah untuk memulai percakapan. Riwayat
                        chat tetap tersimpan saat Anda berpindah halaman.
                      </p>
                    </>
                  )}
                </div>
              ) : (
                turns.map((turn) => (
                  <div
                    key={turn.id}
                    className={`flex flex-col ${
                      turn.role === "user" ? "items-end" : "items-start"
                    }`}
                  >
                    <div
                      className={`max-w-[90%] rounded-lg px-3.5 py-2.5 text-sm ${
                        turn.role === "user"
                          ? "bg-primary text-primary-foreground whitespace-pre-wrap"
                          : "border border-border/70 bg-card text-foreground space-y-2.5"
                      }`}
                    >
                      {turn.role === "assistant" &&
                        turn.usedUniversalProtocol && (
                          <div className="inline-flex items-center gap-1.5 rounded-full bg-primary/10 px-2.5 py-0.5 text-[10px] font-medium text-primary">
                            <Sparkles className="h-3 w-3" />
                            Mode Skill Universal · Kompatibel AI Cloud Gratisan
                          </div>
                        )}

                      {turn.role === "assistant" &&
                        turn.toolSteps &&
                        turn.toolSteps.length > 0 && (
                          <div className="space-y-1.5">
                            {turn.toolSteps.map((step) => (
                              <ToolStepCard key={step.id} step={step} />
                            ))}
                          </div>
                        )}

                      <div className="whitespace-pre-wrap break-words">
                        {turn.content || (
                          <span className="inline-flex items-center gap-2 animate-pulse text-xs text-muted-foreground">
                            <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            {thinkingStatus
                              ? `Langkah ${thinkingStatus.step}/${thinkingStatus.maxSteps}${
                                  thinkingStatus.universalMode
                                    ? " (Mode Skill Universal)"
                                    : ""
                                } · Memproses...`
                              : "Menunggu respon upstream..."}
                          </span>
                        )}
                      </div>
                    </div>

                    {turn.meta && (
                      <div className="mt-1 flex flex-wrap items-center gap-2 text-[10px] text-muted-foreground">
                        {turn.meta.providerSlug && (
                          <span className="font-mono">
                            AI: {turn.meta.providerSlug}
                          </span>
                        )}
                        {turn.meta.actualModel && (
                          <span className="font-mono">
                            · {turn.meta.actualModel}
                          </span>
                        )}
                        <span>· {turn.meta.latencyMs} ms</span>
                        {turn.content && (
                          <button
                            type="button"
                            onClick={() => {
                              void navigator.clipboard.writeText(turn.content);
                              setCopiedTurnId(turn.id);
                              setTimeout(
                                () =>
                                  setCopiedTurnId((p) =>
                                    p === turn.id ? null : p,
                                  ),
                                1500,
                              );
                            }}
                            className="inline-flex items-center gap-1 hover:text-foreground"
                          >
                            {copiedTurnId === turn.id ? (
                              <>
                                <Check className="h-3 w-3 text-emerald-500" />
                                Tersalin
                              </>
                            ) : (
                              <>
                                <Copy className="h-3 w-3" />
                                Salin
                              </>
                            )}
                          </button>
                        )}
                      </div>
                    )}
                  </div>
                ))
              )}

              {/* Interactive Human-in-the-Loop Approval Card */}
              {pendingApproval && (
                <div className="rounded-lg border-2 border-amber-500/60 bg-amber-500/10 p-3.5 space-y-2.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex items-center gap-2 text-xs font-semibold text-amber-300">
                      <ShieldAlert className="h-4 w-4 shrink-0" />
                      <span>
                        Persetujuan Diperlukan — AI Meminta Izin Akses Laptop
                      </span>
                    </div>
                    <Badge variant="warning" className="text-[10px]">
                      {riskLabel(pendingApproval.risk)}
                    </Badge>
                  </div>

                  <div className="space-y-1 text-xs text-foreground">
                    <p className="font-medium">{pendingApproval.summary}</p>
                    <p className="font-mono text-[11px] text-muted-foreground">
                      Target: {pendingApproval.target}
                    </p>
                  </div>

                  {pendingApproval.details && (
                    <pre className="max-h-40 overflow-auto rounded-md border border-border/70 bg-background/90 p-2.5 font-mono text-xs text-foreground whitespace-pre-wrap break-all">
                      {pendingApproval.toolName === "run_command"
                        ? `$ ${pendingApproval.details}`
                        : pendingApproval.details}
                    </pre>
                  )}

                  <div className="flex flex-wrap items-center gap-2 pt-1">
                    <Button
                      type="button"
                      size="sm"
                      disabled={isSubmittingApproval}
                      onClick={() => void approvePendingTool("approve")}
                      className="bg-emerald-600 text-white hover:bg-emerald-700"
                    >
                      <Check className="h-3.5 w-3.5" />
                      Izinkan Aksi Ini
                    </Button>
                    <Button
                      type="button"
                      size="sm"
                      variant="destructive"
                      disabled={isSubmittingApproval}
                      onClick={() => void approvePendingTool("deny")}
                    >
                      <XCircle className="h-3.5 w-3.5" />
                      Tolak
                    </Button>
                  </div>
                </div>
              )}

              <div ref={chatEndRef} />
            </div>

            {/* Composer */}
            <form onSubmit={handleSend} className="space-y-2">
              <Textarea
                rows={3}
                value={promptInput}
                onChange={(e) => setPromptInput(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey) {
                    e.preventDefault();
                    void handleSend();
                  }
                }}
                placeholder={
                  usingLocalAgent
                    ? "Ketik perintah untuk AI (mis: cek isi folder ini, buat file, atau jalankan terminal)... Enter untuk kirim"
                    : "Ketik pesan percobaan... (Enter untuk kirim, Shift+Enter baris baru)"
                }
                disabled={!activeModel || isSending}
              />
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
                  <ShieldCheck className="h-3.5 w-3.5 text-emerald-400" />
                  {saveHistory
                    ? "Riwayat tersimpan lokal di perangkat Anda — tidak masuk DB/log gateway."
                    : "Mode tanpa simpan aktif: riwayat hanya di memori sesi ini."}
                </span>
                {isSending ? (
                  <Button
                    type="button"
                    variant="destructive"
                    size="sm"
                    onClick={stopActiveRun}
                  >
                    <Square className="h-3.5 w-3.5" />
                    Stop
                  </Button>
                ) : (
                  <Button
                    type="submit"
                    size="sm"
                    disabled={!activeModel || !promptInput.trim()}
                  >
                    <Send className="h-3.5 w-3.5" />
                    Kirim
                  </Button>
                )}
              </div>
            </form>
          </CardContent>
        </Card>

        {/* Right Column: Live Execution Inspector & Parameters */}
        <div className="space-y-5 xl:col-span-3">
          <Card>
            <CardHeader className="pb-3">
              <CardTitle className="flex items-center gap-2 text-base">
                <Cpu className="h-4 w-4 text-primary" />
                Execution Inspector
              </CardTitle>
              <CardDescription>
                Metadata routing &amp; telemetri dari panggilan terakhir.
              </CardDescription>
            </CardHeader>
            <CardContent className="space-y-2.5 text-xs">
              {!lastMeta ? (
                <p className="py-4 text-center text-muted-foreground">
                  Kirim pesan untuk melihat keputusan routing live di sini.
                </p>
              ) : (
                <>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-muted-foreground">Provider</span>
                    <Badge variant="secondary" className="font-mono">
                      {lastMeta.providerSlug ?? "—"}
                    </Badge>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-muted-foreground">Actual Model</span>
                    <span className="max-w-[155px] truncate font-mono font-medium">
                      {lastMeta.actualModel ?? "—"}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-muted-foreground">
                      Fallback / Substituted
                    </span>
                    <Badge
                      variant={
                        lastMeta.modelSubstituted ? "warning" : "success"
                      }
                    >
                      {lastMeta.modelSubstituted ? "Yes" : "Exact Match"}
                    </Badge>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-muted-foreground">Latency</span>
                    <span className="font-mono">
                      {lastMeta.latencyMs > 0
                        ? `${lastMeta.latencyMs} ms`
                        : "Berjalan..."}
                    </span>
                  </div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-muted-foreground">Request ID</span>
                    <span className="max-w-[145px] truncate font-mono text-[11px]">
                      {lastMeta.requestId ?? "—"}
                    </span>
                  </div>
                  {lastMeta.usage && (
                    <div className="mt-2 rounded-md border border-border/70 bg-muted/30 p-2.5 font-mono text-[11px]">
                      <div>Prompt: {lastMeta.usage.prompt_tokens} tokens</div>
                      <div>
                        Completion: {lastMeta.usage.completion_tokens} tokens
                      </div>
                      <div className="font-semibold text-foreground">
                        Total: {lastMeta.usage.total_tokens} tokens
                      </div>
                    </div>
                  )}
                </>
              )}
            </CardContent>
          </Card>

          <Card>
            <CardHeader className="pb-3">
              <CardTitle className="text-base">Parameter Uji</CardTitle>
            </CardHeader>
            <CardContent className="space-y-3">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <Label className="text-xs">Streaming SSE</Label>
                  <p className="text-[11px] text-muted-foreground">
                    {usingLocalAgent
                      ? "Saat Akses Laptop aktif, agen memakai alur langkah terstruktur per giliran."
                      : activeModelSupportsStreaming
                        ? "Model mendukung streaming SSE."
                        : "Model ini belum mendeklarasikan streaming = Supported; otomatis memakai mode non-streaming."}
                  </p>
                </div>
                <Switch
                  checked={!usingLocalAgent && effectiveStream}
                  disabled={usingLocalAgent || !activeModelSupportsStreaming}
                  onCheckedChange={setStreamEnabled}
                />
              </div>

              <div className="flex items-center justify-between gap-2">
                <div>
                  <Label className="text-xs">Allow Fallback</Label>
                  <p className="text-[11px] text-muted-foreground">
                    Kirim header fallback eksplisit.
                  </p>
                </div>
                <Switch
                  checked={allowFallback}
                  onCheckedChange={setAllowFallback}
                />
              </div>

              <div className="grid grid-cols-2 gap-3">
                <div className="space-y-1">
                  <Label htmlFor="pg-temp" className="text-xs">
                    Temperature
                  </Label>
                  <Input
                    id="pg-temp"
                    type="number"
                    step="0.1"
                    min="0"
                    max="2"
                    value={temperature}
                    onChange={(e) => setTemperature(e.target.value)}
                  />
                </div>
                <div className="space-y-1">
                  <Label htmlFor="pg-max" className="text-xs">
                    Max Tokens
                  </Label>
                  <Input
                    id="pg-max"
                    type="number"
                    min="1"
                    max="32768"
                    value={maxTokens}
                    onChange={(e) => setMaxTokens(e.target.value)}
                  />
                </div>
              </div>

              <div className="space-y-1">
                <Label htmlFor="pg-sys" className="text-xs">
                  Instruksi Tambahan (Opsional)
                </Label>
                <Textarea
                  id="pg-sys"
                  rows={3}
                  className="text-xs"
                  value={systemPrompt}
                  onChange={(e) => setSystemPrompt(e.target.value)}
                />
              </div>
            </CardContent>
          </Card>
        </div>
      </div>

      <Dialog open={snippetOpen} onOpenChange={setSnippetOpen}>
        <DialogContent className="max-h-[90vh] max-w-2xl overflow-y-auto">
          <DialogHeader>
            <DialogTitle>Kode Siap Tempel untuk Pengaturan Ini</DialogTitle>
            <DialogDescription>
              Salin potongan kode berikut ke aplikasi Anda untuk memanggil model{" "}
              <code className="font-mono">{activeModel}</code> lewat NEUROUTE.
            </DialogDescription>
          </DialogHeader>
          <IntegrationSnippets
            baseUrl={runtimeSettings?.public_base_url}
            models={models}
            policies={policies}
            defaultModel={activeModel}
            defaultPolicyName={selectedPolicy}
          />
          <DialogFooter>
            <Button variant="outline" onClick={() => setSnippetOpen(false)}>
              Tutup
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
