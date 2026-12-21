import { useState } from "react";
import { Check, Copy, Plug, Terminal } from "lucide-react";
import { buildIntegrationSnippets } from "@/lib/presets";
import type { ModelView, RoutingPolicyView } from "@/lib/schemas";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@/components/ui/tabs";

interface IntegrationSnippetsProps {
  baseUrl?: string | null;
  apiKey?: string;
  models: ModelView[];
  policies?: RoutingPolicyView[];
  defaultModel?: string;
  defaultPolicyName?: string;
}

export function IntegrationSnippets({
  baseUrl,
  apiKey,
  models,
  policies = [],
  defaultModel,
  defaultPolicyName,
}: IntegrationSnippetsProps) {
  const inferredBase =
    baseUrl && baseUrl.trim().length > 0
      ? baseUrl.trim()
      : typeof window !== "undefined"
        ? window.location.origin
        : "http://127.0.0.1:8080";

  const enabledModels = models.filter((m) => m.status === "enabled");
  const modelOptions = Array.from(
    new Set(enabledModels.map((m) => m.model_identifier)),
  );

  const [selectedModel, setSelectedModel] = useState(
    defaultModel || modelOptions[0] || "gpt-4o-mini",
  );
  const [selectedPolicy, setSelectedPolicy] = useState(defaultPolicyName || "");
  const [copiedId, setCopiedId] = useState<string | null>(null);

  const snippets = buildIntegrationSnippets({
    baseUrl: inferredBase,
    apiKey: apiKey || "nrk_TEMPEL_VIRTUAL_API_KEY_ANDA",
    model: selectedModel,
    policyName: selectedPolicy || undefined,
  });

  const handleCopy = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      setTimeout(() => setCopiedId((prev) => (prev === id ? null : prev)), 1800);
    } catch {
      // Clipboard API unavailable in insecure context
    }
  };

  return (
    <div className="space-y-3 rounded-lg border border-border/80 bg-card/60 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <Plug className="h-4 w-4 text-primary" />
          <h3 className="text-sm font-semibold">
            Tinggal Tempel ke Aplikasi Anda (OpenAI-Compatible)
          </h3>
        </div>
        <Badge variant="info" className="font-mono text-[10px]">
          {snippets.v1BaseUrl}
        </Badge>
      </div>

      <div className="grid gap-2 sm:grid-cols-2">
        <div className="space-y-1">
          <label className="text-[11px] text-muted-foreground">
            Model Target
          </label>
          <select
            className="h-8 w-full rounded-md border border-input bg-background px-2 text-xs font-mono"
            value={selectedModel}
            onChange={(e) => setSelectedModel(e.target.value)}
          >
            {modelOptions.length === 0 ? (
              <option value="gpt-4o-mini">gpt-4o-mini (contoh)</option>
            ) : (
              modelOptions.map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))
            )}
          </select>
        </div>

        <div className="space-y-1">
          <label className="text-[11px] text-muted-foreground">
            Routing Policy (Opsional)
          </label>
          <select
            className="h-8 w-full rounded-md border border-input bg-background px-2 text-xs"
            value={selectedPolicy}
            onChange={(e) => setSelectedPolicy(e.target.value)}
          >
            <option value="">Default Gateway / Key Policy</option>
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

      <Tabs defaultValue="env" className="w-full">
        <TabsList className="grid w-full grid-cols-5">
          <TabsTrigger value="env">.env</TabsTrigger>
          <TabsTrigger value="js">JS / TS</TabsTrigger>
          <TabsTrigger value="python">Python</TabsTrigger>
          <TabsTrigger value="curl">cURL</TabsTrigger>
          <TabsTrigger value="ide">Cursor / IDE</TabsTrigger>
        </TabsList>

        {(
          [
            ["env", snippets.env],
            ["js", snippets.javascript],
            ["python", snippets.python],
            ["curl", snippets.curl],
          ] as const
        ).map(([tabKey, code]) => (
          <TabsContent key={tabKey} value={tabKey} className="mt-2">
            <div className="relative rounded-md border border-border bg-black/40 p-3">
              <Button
                type="button"
                size="sm"
                variant="secondary"
                className="absolute right-2 top-2 h-7 px-2 text-xs"
                onClick={() => void handleCopy(tabKey, code)}
              >
                {copiedId === tabKey ? (
                  <>
                    <Check className="h-3.5 w-3.5 text-emerald-400" />
                    Tersalin!
                  </>
                ) : (
                  <>
                    <Copy className="h-3.5 w-3.5" />
                    Salin
                  </>
                )}
              </Button>
              <pre className="overflow-x-auto pr-20 font-mono text-xs leading-relaxed text-emerald-200/95">
                <code>{code}</code>
              </pre>
            </div>
          </TabsContent>
        ))}

        <TabsContent value="ide" className="mt-2">
          <div className="space-y-2 rounded-md border border-border bg-muted/30 p-3 text-xs">
            <div className="flex items-center gap-1.5 text-muted-foreground">
              <Terminal className="h-3.5 w-3.5" />
              <span>
                Tempel 3 nilai berikut ke Cursor, Cline, Continue, Open WebUI, atau
                klien OpenAI-compatible apa pun:
              </span>
            </div>
            {[
              { id: "ide-url", label: "Base URL", value: snippets.v1BaseUrl },
              {
                id: "ide-key",
                label: "API Key",
                value: apiKey || "nrk_TEMPEL_VIRTUAL_API_KEY_ANDA",
              },
              { id: "ide-model", label: "Model ID", value: selectedModel },
            ].map((row) => (
              <div
                key={row.id}
                className="flex items-center justify-between gap-2 rounded border border-border/70 bg-background/70 px-3 py-2"
              >
                <div className="min-w-0">
                  <div className="text-[10px] uppercase tracking-wider text-muted-foreground">
                    {row.label}
                  </div>
                  <div className="truncate font-mono text-xs font-medium">
                    {row.value}
                  </div>
                </div>
                <Button
                  type="button"
                  size="sm"
                  variant="outline"
                  className="h-7 shrink-0 text-xs"
                  onClick={() => void handleCopy(row.id, row.value)}
                >
                  {copiedId === row.id ? (
                    <Check className="h-3.5 w-3.5 text-emerald-400" />
                  ) : (
                    <Copy className="h-3.5 w-3.5" />
                  )}
                  {copiedId === row.id ? "Tersalin" : "Salin"}
                </Button>
              </div>
            ))}
          </div>
        </TabsContent>
      </Tabs>
    </div>
  );
}
