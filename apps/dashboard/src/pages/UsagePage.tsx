import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  AlertCircle,
  BarChart3,
  Coins,
  Download,
  Hash,
  Info,
} from "lucide-react";
import {
  Bar,
  BarChart,
  CartesianGrid,
  Legend,
  ResponsiveContainer,
  Tooltip,
  XAxis,
  YAxis,
} from "recharts";
import {
  ApiRequestError,
  downloadUsageCsv,
  fetchUsageReport,
  listModels,
  listProviders,
} from "@/lib/api";
import { formatNumber, formatTimestamp } from "@/lib/utils";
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

function usageStatusVariant(status: string) {
  if (status === "complete") return "success" as const;
  if (status === "partial") return "warning" as const;
  return "outline" as const;
}

function costStatusVariant(status: string) {
  if (
    status === "calculated_from_provider_usage" ||
    status === "provider_reported"
  ) {
    return "info" as const;
  }
  if (status === "estimated") return "warning" as const;
  return "outline" as const;
}

export function UsagePage() {
  const [providerFilter, setProviderFilter] = useState("all");
  const [modelFilter, setModelFilter] = useState("all");
  const [exportError, setExportError] = useState<string | null>(null);

  const queryParams = {
    provider_id: providerFilter !== "all" ? providerFilter : undefined,
    model_id: modelFilter !== "all" ? modelFilter : undefined,
    limit: 200,
  };

  const { data: report, isLoading, error } = useQuery({
    queryKey: ["admin", "usage", queryParams],
    queryFn: () => fetchUsageReport(queryParams),
  });

  const { data: providers } = useQuery({
    queryKey: ["admin", "providers"],
    queryFn: listProviders,
  });

  const { data: models } = useQuery({
    queryKey: ["admin", "models"],
    queryFn: listModels,
  });

  const handleCsvExport = async () => {
    setExportError(null);
    try {
      await downloadUsageCsv(queryParams);
    } catch (err) {
      setExportError(
        err instanceof ApiRequestError
          ? err.message
          : "Failed to export usage CSV.",
      );
    }
  };

  // Aggregate tokens per model for Recharts BarChart
  const tokensByModelMap = new Map<
    string,
    { model: string; input_tokens: number; output_tokens: number }
  >();
  for (const row of report?.data ?? []) {
    const existing = tokensByModelMap.get(row.model_identifier) ?? {
      model: row.model_identifier,
      input_tokens: 0,
      output_tokens: 0,
    };
    existing.input_tokens += row.input_tokens ?? 0;
    existing.output_tokens += row.output_tokens ?? 0;
    tokensByModelMap.set(row.model_identifier, existing);
  }
  const tokensByModelChart = Array.from(tokensByModelMap.values());

  const accuracyChart = report
    ? [
        {
          label: "Calculated",
          records: report.summary.calculated_cost_records,
        },
        {
          label: "Provider Reported",
          records: report.summary.provider_reported_cost_records,
        },
        {
          label: "Estimated",
          records: report.summary.estimated_cost_records,
        },
        {
          label: "Unavailable",
          records: report.summary.unavailable_cost_records,
        },
      ]
    : [];

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <div>
          <h1 className="text-2xl font-bold tracking-tight">
            Usage &amp; Cost Analytics
          </h1>
          <p className="text-sm text-muted-foreground">
            Honest token accounting and historical pricing ledger — missing or
            disconnected usage is never fabricated.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Select value={providerFilter} onValueChange={setProviderFilter}>
            <SelectTrigger className="w-44">
              <SelectValue placeholder="All providers" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">All Providers</SelectItem>
              {providers?.map((p) => (
                <SelectItem key={p.id} value={p.id}>
                  {p.slug}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>

          <Select value={modelFilter} onValueChange={setModelFilter}>
            <SelectTrigger className="w-48">
              <SelectValue placeholder="All models" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">All Models</SelectItem>
              {models?.map((m) => (
                <SelectItem key={m.id} value={m.id}>
                  {m.model_identifier}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>

          <Button
            variant="outline"
            onClick={() => {
              void handleCsvExport();
            }}
          >
            <Download className="h-4 w-4" />
            Export CSV
          </Button>
        </div>
      </div>

      {exportError && (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Export Failed</AlertTitle>
          <AlertDescription>{exportError}</AlertDescription>
        </Alert>
      )}

      {isLoading ? (
        <Skeleton className="h-64" />
      ) : error || !report ? (
        <Alert variant="destructive">
          <AlertCircle className="h-4 w-4" />
          <AlertTitle>Failed to load usage report</AlertTitle>
          <AlertDescription>
            {error instanceof Error ? error.message : "Unknown error."}
          </AlertDescription>
        </Alert>
      ) : (
        <>
          <div className="grid gap-4 sm:grid-cols-2 lg:grid-cols-4">
            <Card>
              <CardHeader className="flex flex-row items-center justify-between pb-2">
                <CardDescription>Metered Requests</CardDescription>
                <Hash className="h-4 w-4 text-primary" />
              </CardHeader>
              <CardContent>
                <div className="text-2xl font-bold">
                  {formatNumber(report.summary.total_records)}
                </div>
                <p className="mt-1 text-xs text-muted-foreground">
                  {report.summary.complete_usage_records} complete ·{" "}
                  {report.summary.partial_usage_records} partial ·{" "}
                  {report.summary.missing_usage_records} missing
                </p>
              </CardContent>
            </Card>

            <Card>
              <CardHeader className="flex flex-row items-center justify-between pb-2">
                <CardDescription>Total Tokens</CardDescription>
                <BarChart3 className="h-4 w-4 text-cyan-400" />
              </CardHeader>
              <CardContent>
                <div className="text-2xl font-bold">
                  {formatNumber(report.summary.total_tokens)}
                </div>
                <p className="mt-1 text-xs text-muted-foreground">
                  In: {formatNumber(report.summary.total_input_tokens)} · Out:{" "}
                  {formatNumber(report.summary.total_output_tokens)}
                </p>
              </CardContent>
            </Card>

            <Card>
              <CardHeader className="flex flex-row items-center justify-between pb-2">
                <CardDescription>Total Cost (By Currency)</CardDescription>
                <Coins className="h-4 w-4 text-emerald-400" />
              </CardHeader>
              <CardContent>
                {report.summary.total_cost_by_currency.length === 0 ? (
                  <div className="text-lg font-semibold text-muted-foreground">
                    Unavailable
                  </div>
                ) : (
                  <div className="space-y-1">
                    {report.summary.total_cost_by_currency.map((c) => (
                      <div
                        key={c.currency}
                        className="font-mono text-xl font-bold text-emerald-300"
                      >
                        {c.currency} {c.amount}
                      </div>
                    ))}
                  </div>
                )}
                <p className="mt-1 text-xs text-muted-foreground">
                  Historical pricing locked at request time
                </p>
              </CardContent>
            </Card>

            <Card>
              <CardHeader className="flex flex-row items-center justify-between pb-2">
                <CardDescription>Cost Accuracy</CardDescription>
                <Info className="h-4 w-4 text-amber-400" />
              </CardHeader>
              <CardContent>
                <div className="text-2xl font-bold">
                  {formatNumber(
                    report.summary.calculated_cost_records +
                      report.summary.provider_reported_cost_records,
                  )}
                </div>
                <p className="mt-1 text-xs text-muted-foreground">
                  Exact · {report.summary.estimated_cost_records} est ·{" "}
                  {report.summary.unavailable_cost_records} unavailable
                </p>
              </CardContent>
            </Card>
          </div>

          <div className="grid gap-6 lg:grid-cols-2">
            <Card>
              <CardHeader>
                <CardTitle>Token Volume by Model</CardTitle>
                <CardDescription>
                  Input vs output tokens reported by upstream providers.
                </CardDescription>
              </CardHeader>
              <CardContent className="h-64">
                {tokensByModelChart.length === 0 ? (
                  <div className="flex h-full items-center justify-center text-xs text-muted-foreground">
                    No usage data matching current filters.
                  </div>
                ) : (
                  <ResponsiveContainer width="100%" height="100%">
                    <BarChart data={tokensByModelChart}>
                      <CartesianGrid strokeDasharray="3 3" stroke="#1e293b" />
                      <XAxis
                        dataKey="model"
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
                      <Legend />
                      <Bar
                        dataKey="input_tokens"
                        name="Input Tokens"
                        fill="#6366f1"
                        radius={[4, 4, 0, 0]}
                      />
                      <Bar
                        dataKey="output_tokens"
                        name="Output Tokens"
                        fill="#22d3ee"
                        radius={[4, 4, 0, 0]}
                      />
                    </BarChart>
                  </ResponsiveContainer>
                )}
              </CardContent>
            </Card>

            <Card>
              <CardHeader>
                <CardTitle>Cost Accuracy Distribution</CardTitle>
                <CardDescription>
                  Breakdown of canonical cost_status flags (FR-USAGE-003).
                </CardDescription>
              </CardHeader>
              <CardContent className="h-64">
                <ResponsiveContainer width="100%" height="100%">
                  <BarChart data={accuracyChart}>
                    <CartesianGrid strokeDasharray="3 3" stroke="#1e293b" />
                    <XAxis
                      dataKey="label"
                      tick={{ fill: "#94a3b8", fontSize: 11 }}
                    />
                    <YAxis
                      allowDecimals={false}
                      tick={{ fill: "#94a3b8", fontSize: 11 }}
                    />
                    <Tooltip
                      contentStyle={{
                        backgroundColor: "#0f172a",
                        border: "1px solid #1e293b",
                        borderRadius: "8px",
                      }}
                    />
                    <Bar
                      dataKey="records"
                      name="Records"
                      fill="#10b981"
                      radius={[4, 4, 0, 0]}
                    />
                  </BarChart>
                </ResponsiveContainer>
              </CardContent>
            </Card>
          </div>

          <Card>
            <CardHeader>
              <CardTitle>Usage Ledger</CardTitle>
              <CardDescription>
                Append-only usage records (zero prompt or response content).
              </CardDescription>
            </CardHeader>
            <CardContent>
              {report.data.length === 0 ? (
                <p className="py-8 text-center text-sm text-muted-foreground">
                  No usage records found.
                </p>
              ) : (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Request ID</TableHead>
                      <TableHead>Provider / Model</TableHead>
                      <TableHead>Tokens (In / Out / Total)</TableHead>
                      <TableHead>Cost</TableHead>
                      <TableHead>Usage Status</TableHead>
                      <TableHead>Cost Status</TableHead>
                      <TableHead>Recorded At</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {report.data.map((r) => (
                      <TableRow key={r.id}>
                        <TableCell className="font-mono text-xs">
                          {r.request_id}
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          {r.provider_slug}/{r.model_identifier}
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          {formatNumber(r.input_tokens)} /{" "}
                          {formatNumber(r.output_tokens)} /{" "}
                          {formatNumber(r.total_tokens)}
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          {r.cost_amount && r.currency
                            ? `${r.currency} ${r.cost_amount}`
                            : "—"}
                        </TableCell>
                        <TableCell>
                          <Badge variant={usageStatusVariant(r.usage_status)}>
                            {r.usage_status}
                          </Badge>
                        </TableCell>
                        <TableCell>
                          <Badge variant={costStatusVariant(r.cost_status)}>
                            {r.cost_status}
                          </Badge>
                        </TableCell>
                        <TableCell className="text-xs text-muted-foreground">
                          {formatTimestamp(r.recorded_at)}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </CardContent>
          </Card>
        </>
      )}
    </div>
  );
}
