import { useQuery } from "@tanstack/react-query";
import {
  Activity,
  AlertTriangle,
  CheckCircle2,
  Database,
  GitBranch,
  RefreshCw,
  Server,
} from "lucide-react";
import {
  Bar,
  BarChart,
  CartesianGrid,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import {
  fetchMonitoringSnapshot,
  listApiKeys,
  listModels,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { formatTimestamp } from "@/lib/utils";
import { QuickStartWizard } from "@/components/QuickStartWizard";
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
import { Skeleton } from "@/components/ui/skeleton";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/table";

function healthVariant(status: string) {
  switch (status.toLowerCase()) {
    case "healthy":
    case "up":
    case "selected":
      return "success" as const;
    case "degraded":
    case "retry":
    case "fallback":
      return "warning" as const;
    case "unavailable":
    case "down":
    case "failed":
    case "circuit_open":
    case "aborted":
      return "destructive" as const;
    default:
      return "outline" as const;
  }
}

export function MonitoringPage() {
  const { hasPermission } = useAuth();
  const { data, isLoading, error, refetch, isFetching } = useQuery({
    queryKey: ["admin", "monitoring"],
    queryFn: fetchMonitoringSnapshot,
    refetchInterval: 15_000,
  });

  const { data: models = [] } = useQuery({
    queryKey: ["admin", "models"],
    queryFn: listModels,
    enabled: hasPermission("models:read"),
  });

  const { data: apiKeys = [] } = useQuery({
    queryKey: ["admin", "api-keys"],
    queryFn: () => listApiKeys(false),
    enabled: hasPermission("api_keys:read"),
  });

  if (isLoading) {
    return (
      <div className="space-y-4">
        <Skeleton className="h-8 w-56" />
        <div className="grid gap-4 md:grid-cols-4">
          <Skeleton className="h-28" />
          <Skeleton className="h-28" />
          <Skeleton className="h-28" />
          <Skeleton className="h-28" />
        </div>
        <Skeleton className="h-64" />
      </div>
    );
  }

  if (error || !data) {
    return (
      <Alert variant="destructive">
        <AlertTriangle className="h-4 w-4" />
        <AlertTitle>Failed to load monitoring telemetry</AlertTitle>
        <AlertDescription>
          {error instanceof Error ? error.message : "Unknown error."}
        </AlertDescription>
      </Alert>
    );
  }

  const healthyCount = data.provider_health.filter(
    (p) => p.health_status === "healthy",
  ).length;

  const latencyChartData = data.provider_health
    .filter((p) => p.latency_ms !== null)
    .map((p) => ({
      provider: p.slug,
      latency_ms: p.latency_ms ?? 0,
    }));

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            System Monitoring
          </h1>
          <p className="text-sm text-muted-foreground">
            Live gateway readiness, provider health, prompt-free routing traces,
            and failover events.
          </p>
        </div>
        <div className="flex items-center gap-2">
          <Badge variant="outline" className="font-mono">
            v{data.service_version}
          </Badge>
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              void refetch();
            }}
            disabled={isFetching}
          >
            <RefreshCw
              className={`h-3.5 w-3.5 ${isFetching ? "animate-spin" : ""}`}
            />
            Refresh
          </Button>
        </div>
      </div>

      {/* Quick-Start Plug-and-Play Guide */}
      <QuickStartWizard
        providerCount={data.provider_health.length}
        modelCount={models.length}
        apiKeyCount={apiKeys.filter((k) => k.active).length}
        requestCount={data.recent_routing_decisions.length}
      />

      {/* KPI Cards */}
      <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <Card>
          <CardHeader className="flex flex-row items-center justify-between pb-2">
            <CardDescription>Gateway Readiness</CardDescription>
            <CheckCircle2 className="h-4 w-4 text-emerald-400" />
          </CardHeader>
          <CardContent>
            <div className="text-2xl font-bold">
              {data.ready ? "Ready" : "Not Ready"}
            </div>
            <p className="mt-1 text-xs text-muted-foreground">
              Liveness &amp; DB probe status
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between pb-2">
            <CardDescription>PostgreSQL Probe</CardDescription>
            <Database className="h-4 w-4 text-cyan-400" />
          </CardHeader>
          <CardContent>
            <div className="flex items-baseline gap-2">
              <span className="text-2xl font-bold uppercase">
                {data.database.status}
              </span>
              {data.database.latency_ms !== null &&
                data.database.latency_ms !== undefined && (
                  <span className="font-mono text-xs text-muted-foreground">
                    {data.database.latency_ms} ms
                  </span>
                )}
            </div>
            <p className="mt-1 text-xs text-muted-foreground">
              Primary metadata &amp; ledger store
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between pb-2">
            <CardDescription>Provider Health</CardDescription>
            <Server className="h-4 w-4 text-primary" />
          </CardHeader>
          <CardContent>
            <div className="text-2xl font-bold">
              {healthyCount} / {data.provider_health.length}
            </div>
            <p className="mt-1 text-xs text-muted-foreground">
              Verified healthy providers
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between pb-2">
            <CardDescription>Recent Failovers</CardDescription>
            <Activity className="h-4 w-4 text-amber-400" />
          </CardHeader>
          <CardContent>
            <div className="text-2xl font-bold">
              {data.recent_failovers.length}
            </div>
            <p className="mt-1 text-xs text-muted-foreground">
              Retry, fallback &amp; circuit events
            </p>
          </CardContent>
        </Card>
      </div>

      {/* Provider Health Table + Latency Chart */}
      <div className="grid gap-6 lg:grid-cols-3">
        <Card className="lg:col-span-2">
          <CardHeader>
            <CardTitle>Provider Health Status</CardTitle>
            <CardDescription>
              Latest health check observations per configured AI provider.
            </CardDescription>
          </CardHeader>
          <CardContent>
            {data.provider_health.length === 0 ? (
              <p className="py-8 text-center text-sm text-muted-foreground">
                No providers configured yet. Add one under Providers.
              </p>
            ) : (
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>Provider</TableHead>
                    <TableHead>Type</TableHead>
                    <TableHead>Health</TableHead>
                    <TableHead>Latency</TableHead>
                    <TableHead>Checked At</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {data.provider_health.map((p) => (
                    <TableRow key={p.provider_id}>
                      <TableCell>
                        <div className="font-medium">{p.name}</div>
                        <div className="font-mono text-xs text-muted-foreground">
                          {p.slug}
                        </div>
                      </TableCell>
                      <TableCell>
                        <Badge variant="secondary">{p.provider_type}</Badge>
                      </TableCell>
                      <TableCell>
                        <Badge variant={healthVariant(p.health_status)}>
                          {p.health_status}
                        </Badge>
                      </TableCell>
                      <TableCell className="font-mono text-xs">
                        {p.latency_ms !== null ? `${p.latency_ms} ms` : "—"}
                      </TableCell>
                      <TableCell className="text-xs text-muted-foreground">
                        {formatTimestamp(p.checked_at)}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            )}
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>Health Check Latency (ms)</CardTitle>
            <CardDescription>Last observed connection latency.</CardDescription>
          </CardHeader>
          <CardContent className="h-64">
            {latencyChartData.length === 0 ? (
              <div className="flex h-full items-center justify-center text-center text-xs text-muted-foreground">
                Run a provider connection test to populate latency metrics.
              </div>
            ) : (
              <ResponsiveContainer width="100%" height="100%">
                <BarChart data={latencyChartData}>
                  <CartesianGrid strokeDasharray="3 3" stroke="#1e293b" />
                  <XAxis
                    dataKey="provider"
                    tick={{ fill: "#94a3b8", fontSize: 11 }}
                  />
                  <YAxis tick={{ fill: "#94a3b8", fontSize: 11 }} />
                  <Tooltip
                    contentStyle={{
                      backgroundColor: "#0f172a",
                      border: "1px solid #1e293b",
                      borderRadius: "8px",
                    }}
                  />
                  <Bar dataKey="latency_ms" fill="#6366f1" radius={[4, 4, 0, 0]} />
                </BarChart>
              </ResponsiveContainer>
            )}
          </CardContent>
        </Card>
      </div>

      {/* Routing Decision Traces */}
      <Card>
        <CardHeader className="flex flex-row items-center justify-between">
          <div>
            <CardTitle className="flex items-center gap-2">
              <GitBranch className="h-4 w-4 text-primary" />
              Recent Routing Decisions
            </CardTitle>
            <CardDescription>
              Deterministic routing traces (prompt-free &amp; secret-free;
              explicit substitution visibility).
            </CardDescription>
          </div>
        </CardHeader>
        <CardContent>
          {data.recent_routing_decisions.length === 0 ? (
            <p className="py-6 text-center text-sm text-muted-foreground">
              No routing decisions recorded yet.
            </p>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Request ID</TableHead>
                  <TableHead>Strategy / Policy</TableHead>
                  <TableHead>Requested → Selected</TableHead>
                  <TableHead>Outcome</TableHead>
                  <TableHead>Time</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {data.recent_routing_decisions.map((d) => (
                  <TableRow key={d.id}>
                    <TableCell className="font-mono text-xs">
                      {d.request_id}
                    </TableCell>
                    <TableCell>
                      <Badge variant="secondary">{d.strategy}</Badge>
                      {d.policy_name && (
                        <span className="ml-2 text-xs text-muted-foreground">
                          {d.policy_name}
                        </span>
                      )}
                    </TableCell>
                    <TableCell className="font-mono text-xs">
                      <span>{d.requested_model}</span>
                      {d.selected_model_identifier && (
                        <span className="text-muted-foreground">
                          {" "}
                          → {d.selected_provider_slug}/
                          {d.selected_model_identifier}
                        </span>
                      )}
                      {d.model_substituted && (
                        <Badge variant="warning" className="ml-2">
                          substituted
                        </Badge>
                      )}
                    </TableCell>
                    <TableCell>
                      <Badge variant={healthVariant(d.outcome)}>
                        {d.outcome}
                      </Badge>
                      {d.error_code && (
                        <span className="ml-1.5 font-mono text-[11px] text-red-300">
                          {d.error_code}
                        </span>
                      )}
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {formatTimestamp(d.decided_at)}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>

      {/* Failover Events */}
      <Card>
        <CardHeader>
          <CardTitle>Recent Failover &amp; Circuit Breaker Events</CardTitle>
          <CardDescription>
            Safe retry backoffs, explicit fallbacks, and open circuit bypasses.
          </CardDescription>
        </CardHeader>
        <CardContent>
          {data.recent_failovers.length === 0 ? (
            <p className="py-6 text-center text-sm text-muted-foreground">
              No failover events recorded.
            </p>
          ) : (
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Request ID</TableHead>
                  <TableHead>Attempt</TableHead>
                  <TableHead>Failure Class</TableHead>
                  <TableHead>Action</TableHead>
                  <TableHead>Route</TableHead>
                  <TableHead>Reason</TableHead>
                  <TableHead>Time</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {data.recent_failovers.map((f) => (
                  <TableRow key={f.id}>
                    <TableCell className="font-mono text-xs">
                      {f.request_id}
                    </TableCell>
                    <TableCell className="font-mono text-xs">
                      #{f.attempt_number}
                    </TableCell>
                    <TableCell>
                      <Badge variant="outline">{f.failure_class}</Badge>
                    </TableCell>
                    <TableCell>
                      <Badge variant={healthVariant(f.action)}>
                        {f.action}
                      </Badge>
                    </TableCell>
                    <TableCell className="font-mono text-xs text-muted-foreground">
                      {f.from_provider_slug ?? "—"} →{" "}
                      {f.to_provider_slug ?? "—"}
                    </TableCell>
                    <TableCell className="max-w-xs truncate text-xs">
                      {f.reason}
                    </TableCell>
                    <TableCell className="text-xs text-muted-foreground">
                      {formatTimestamp(f.occurred_at)}
                    </TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          )}
        </CardContent>
      </Card>
    </div>
  );
}
