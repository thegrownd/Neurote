import React, { useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  AlertCircle,
  Check,
  Code2,
  Copy,
  Cpu,
  MessageSquare,
  Send,
  ShieldCheck,
  Square,
  Trash2,
} from "lucide-react";
import {
  executePlaygroundChat,
  fetchRuntimeSettings,
  listModels,
  listProviders,
  listRoutingPolicies,
  type PlaygroundResponseMeta,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { toFriendlyError, type FriendlyError } from "@/lib/friendly-errors";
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

interface ChatTurn {
  id: string;
  role: "user" | "assistant";
  content: string;
  meta?: PlaygroundResponseMeta;
}

export function PlaygroundPage() {
  const { hasPermission } = useAuth();
  const canUse = hasPermission("playground:use");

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
    () => new Set(providers.filter((p) => p.status === "active").map((p) => p.id)),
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

  const [selectedModel, setSelectedModel] = useState("");
  const [selectedPolicy, setSelectedPolicy] = useState("");
  const [systemPrompt, setSystemPrompt] = useState(
    "You are a helpful, concise AI assistant routed through NEUROUTE.",
  );
  const [temperature, setTemperature] = useState("0.7");
  const [maxTokens, setMaxTokens] = useState("512");
  const [streamEnabled, setStreamEnabled] = useState(true);
  const [allowFallback, setAllowFallback] = useState(true);

  const [turns, setTurns] = useState<ChatTurn[]>([]);
  const [promptInput, setPromptInput] = useState("");
  const [isSending, setIsSending] = useState(false);
  const [errorInfo, setErrorInfo] = useState<FriendlyError | null>(null);
  const [lastMeta, setLastMeta] = useState<PlaygroundResponseMeta | null>(null);
  const [snippetOpen, setSnippetOpen] = useState(false);
  const [copiedTurnId, setCopiedTurnId] = useState<string | null>(null);

  const abortRef = useRef<AbortController | null>(null);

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

  const handleSend = async (event?: React.FormEvent) => {
    event?.preventDefault();
    setErrorInfo(null);

    const text = promptInput.trim();
    if (!text || !activeModel || isSending) return;

    const userTurn: ChatTurn = {
      id: `u-${Date.now()}`,
      role: "user",
      content: text,
    };
    const assistantId = `a-${Date.now() + 1}`;
    const assistantPlaceholder: ChatTurn = {
      id: assistantId,
      role: "assistant",
      content: "",
    };

    const nextHistory = [...turns, userTurn];
    setTurns([...nextHistory, assistantPlaceholder]);
    setPromptInput("");
    setIsSending(true);

    const messages: Array<{
      role: "system" | "user" | "assistant";
      content: string;
    }> = [];
    if (systemPrompt.trim()) {
      messages.push({ role: "system", content: systemPrompt.trim() });
    }
    for (const t of nextHistory) {
      messages.push({ role: t.role, content: t.content });
    }

    const controller = new AbortController();
    abortRef.current = controller;

    const parsedTemp = Number.parseFloat(temperature);
    const parsedMax = Number.parseInt(maxTokens, 10);

    try {
      const result = await executePlaygroundChat(
        {
          model: activeModel,
          messages,
          temperature: Number.isFinite(parsedTemp) ? parsedTemp : undefined,
          max_tokens:
            Number.isFinite(parsedMax) && parsedMax > 0 ? parsedMax : undefined,
          stream: effectiveStream,
          routing_policy: selectedPolicy || undefined,
          allow_fallback: allowFallback,
        },
        {
          signal: controller.signal,
          onHeaders: (hdrMeta) => {
            setLastMeta({
              ...hdrMeta,
              latencyMs: 0,
            });
          },
          onDelta: (delta) => {
            setTurns((prev) =>
              prev.map((item) =>
                item.id === assistantId
                  ? { ...item, content: item.content + delta }
                  : item,
              ),
            );
          },
        },
      );

      setLastMeta(result.meta);
      setTurns((prev) =>
        prev.map((item) =>
          item.id === assistantId
            ? {
                ...item,
                content: result.content || item.content,
                meta: result.meta,
              }
            : item,
        ),
      );
    } catch (err) {
      if (err instanceof DOMException && err.name === "AbortError") {
        setErrorInfo({
          title: "Dibatalkan",
          message: "Streaming dibatalkan oleh pengguna.",
        });
      } else {
        setErrorInfo(toFriendlyError(err));
      }
      setTurns((prev) =>
        prev.filter((item) => item.id !== assistantId || item.content.length > 0),
      );
    } finally {
      abortRef.current = null;
      setIsSending(false);
    }
  };

  const handleStop = () => {
    abortRef.current?.abort();
  };

  if (!canUse) {
    return (
      <Alert variant="warning">
        <AlertCircle className="h-4 w-4" />
        <AlertTitle>Akses Terbatas</AlertTitle>
        <AlertDescription>
          Peran akun Anda (Viewer) bersifat read-only dan tidak memiliki izin
          menjalankan Live Playground.
        </AlertDescription>
      </Alert>
    );
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            Live Chat Playground
          </h1>
          <p className="text-sm text-muted-foreground">
            Uji routing, streaming SSE, dan failover secara langsung di dalam
            aplikasi melalui pipeline produksi NEUROUTE — tanpa perlu membuka
            terminal.
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button
            variant="outline"
            size="sm"
            onClick={() => setSnippetOpen(true)}
            disabled={!activeModel}
          >
            <Code2 className="h-4 w-4" />
            Salin sebagai Kode
          </Button>
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              setTurns([]);
              setLastMeta(null);
              setErrorInfo(null);
            }}
            disabled={turns.length === 0 || isSending}
          >
            <Trash2 className="h-4 w-4" />
            Bersihkan Chat
          </Button>
        </div>
      </div>

      {uniqueModelIds.length === 0 && (
        <Alert variant="warning">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Belum ada model aktif</AlertTitle>
          <AlertDescription>
            Hubungkan provider di menu <strong>Providers</strong> lalu impor
            minimal 1 model di menu <strong>Models &amp; Pricing</strong> untuk
            mulai mencoba Playground.
          </AlertDescription>
        </Alert>
      )}

      <div className="grid gap-6 lg:grid-cols-3">
        {/* Main Chat Area */}
        <Card className="flex flex-col lg:col-span-2">
          <CardHeader className="border-b border-border/60 pb-3">
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="space-y-1">
                <Label className="text-xs">Model</Label>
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

            <div className="min-h-[340px] max-h-[480px] flex-1 space-y-3 overflow-y-auto rounded-lg border border-border/70 bg-muted/20 p-4">
              {turns.length === 0 ? (
                <div className="flex h-full min-h-[280px] flex-col items-center justify-center text-center text-muted-foreground">
                  <MessageSquare className="mb-2 h-8 w-8 opacity-40" />
                  <p className="text-sm font-medium text-foreground/80">
                    Siap Menguji Gateway
                  </p>
                  <p className="mt-1 max-w-sm text-xs">
                    Ketik pesan di bawah untuk melihat bagaimana NEUROUTE
                    memilih provider, mengalirkan SSE, dan menghitung token.
                  </p>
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
                      className={`max-w-[85%] rounded-lg px-3.5 py-2.5 text-sm whitespace-pre-wrap ${
                        turn.role === "user"
                          ? "bg-primary text-primary-foreground"
                          : "border border-border/70 bg-card text-foreground"
                      }`}
                    >
                      {turn.content || (
                        <span className="animate-pulse text-xs text-muted-foreground">
                          Menunggu respon upstream...
                        </span>
                      )}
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
            </div>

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
                placeholder="Ketik pesan percobaan... (Enter untuk kirim, Shift+Enter baris baru)"
                disabled={!activeModel || isSending}
              />
              <div className="flex items-center justify-between">
                <span className="flex items-center gap-1.5 text-[11px] text-muted-foreground">
                  <ShieldCheck className="h-3.5 w-3.5 text-emerald-400" />
                  Privasi default aktif: prompt &amp; jawaban tidak disimpan ke DB/log.
                </span>
                {isSending ? (
                  <Button
                    type="button"
                    variant="destructive"
                    size="sm"
                    onClick={handleStop}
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

        {/* Right Sidebar: Parameters & Live Execution Inspector */}
        <div className="space-y-6">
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
                  <div className="flex items-center justify-between">
                    <span className="text-muted-foreground">Provider</span>
                    <Badge variant="secondary" className="font-mono">
                      {lastMeta.providerSlug ?? "—"}
                    </Badge>
                  </div>
                  <div className="flex items-center justify-between">
                    <span className="text-muted-foreground">Actual Model</span>
                    <span className="font-mono font-medium">
                      {lastMeta.actualModel ?? "—"}
                    </span>
                  </div>
                  <div className="flex items-center justify-between">
                    <span className="text-muted-foreground">
                      Fallback / Substituted
                    </span>
                    <Badge
                      variant={lastMeta.modelSubstituted ? "warning" : "success"}
                    >
                      {lastMeta.modelSubstituted ? "Yes" : "Exact Match"}
                    </Badge>
                  </div>
                  <div className="flex items-center justify-between">
                    <span className="text-muted-foreground">Latency</span>
                    <span className="font-mono">
                      {lastMeta.latencyMs > 0 ? `${lastMeta.latencyMs} ms` : "Streaming..."}
                    </span>
                  </div>
                  <div className="flex items-center justify-between">
                    <span className="text-muted-foreground">Request ID</span>
                    <span className="max-w-[160px] truncate font-mono text-[11px]">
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
              <div className="flex items-center justify-between">
                <div>
                  <Label className="text-xs">Streaming SSE</Label>
                  <p className="text-[11px] text-muted-foreground">
                    {activeModelSupportsStreaming
                      ? "Model harus memiliki capability streaming = Supported."
                      : "Model ini belum mendeklarasikan streaming = Supported; otomatis memakai mode non-streaming."}
                  </p>
                </div>
                <Switch
                  checked={effectiveStream}
                  disabled={!activeModelSupportsStreaming}
                  onCheckedChange={setStreamEnabled}
                />
              </div>

              <div className="flex items-center justify-between">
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
                  System Prompt (Opsional)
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
