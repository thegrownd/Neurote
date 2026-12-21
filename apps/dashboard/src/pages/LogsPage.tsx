import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { AlertCircle, Lock, ScrollText, Shield } from "lucide-react";
import { listAuditLogs, listRequestLogs } from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import { formatNumber, formatTimestamp } from "@/lib/utils";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@/components/ui/card";
import { Input } from "@/components/ui/input";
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

function statusVariant(status: string) {
  if (status === "succeeded") return "success" as const;
  if (status === "cancelled") return "warning" as const;
  return "destructive" as const;
}

export function LogsPage() {
  const { hasPermission } = useAuth();
  const canReadRequests = hasPermission("usage:read");
  const canReadAudits = hasPermission("audit_logs:read");

  const [reqStatusFilter, setReqStatusFilter] = useState("all");
  const [reqIdFilter, setReqIdFilter] = useState("");
  const [auditActionFilter, setAuditActionFilter] = useState("");

  const requestsQuery = useQuery({
    queryKey: ["admin", "requests", reqStatusFilter, reqIdFilter],
    queryFn: () =>
      listRequestLogs({
        status: reqStatusFilter !== "all" ? reqStatusFilter : undefined,
        request_id: reqIdFilter.trim() || undefined,
        limit: 100,
      }),
    enabled: canReadRequests,
  });

  const auditsQuery = useQuery({
    queryKey: ["admin", "audit-logs", auditActionFilter],
    queryFn: () =>
      listAuditLogs({
        action: auditActionFilter.trim() || undefined,
        limit: 100,
      }),
    enabled: canReadAudits,
  });

  return (
    <div className="space-y-6">
      <div>
        <h1 className="text-2xl font-bold tracking-tight">
          Request &amp; Audit Logs
        </h1>
        <p className="text-sm text-muted-foreground">
          Metadata-only request ledger and secret-redacted administrative audit
          trail (org-isolated via backend RBAC).
        </p>
      </div>

      <Alert>
        <Shield className="h-4 w-4 text-emerald-400" />
        <AlertTitle>Privacy by Default (NFR-PRIV-001 / NFR-PRIV-002)</AlertTitle>
        <AlertDescription>
          User prompts and AI response bodies are never stored or displayed. All
          passwords, tokens, and API keys are redacted prior to audit
          persistence.
        </AlertDescription>
      </Alert>

      <Tabs defaultValue="requests">
        <TabsList>
          <TabsTrigger value="requests">Request Logs</TabsTrigger>
          <TabsTrigger value="audit">Audit Logs</TabsTrigger>
        </TabsList>

        <TabsContent value="requests">
          <Card>
            <CardHeader className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <div>
                <CardTitle className="flex items-center gap-2">
                  <ScrollText className="h-4 w-4 text-primary" />
                  Gateway Request Ledger
                </CardTitle>
                <CardDescription>
                  Filter by request correlation ID or completion status.
                </CardDescription>
              </div>
              <div className="flex flex-wrap gap-2">
                <Input
                  className="w-56 font-mono text-xs"
                  placeholder="Exact request_id (req_...)"
                  value={reqIdFilter}
                  onChange={(e) => setReqIdFilter(e.target.value)}
                />
                <Select
                  value={reqStatusFilter}
                  onValueChange={setReqStatusFilter}
                >
                  <SelectTrigger className="w-36">
                    <SelectValue />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="all">All Statuses</SelectItem>
                    <SelectItem value="succeeded">Succeeded</SelectItem>
                    <SelectItem value="failed">Failed</SelectItem>
                    <SelectItem value="cancelled">Cancelled</SelectItem>
                  </SelectContent>
                </Select>
              </div>
            </CardHeader>
            <CardContent>
              {!canReadRequests ? (
                <Alert variant="warning">
                  <Lock className="h-4 w-4" />
                  <AlertTitle>Permission Required</AlertTitle>
                  <AlertDescription>
                    Your role does not grant <code>usage:read</code>.
                  </AlertDescription>
                </Alert>
              ) : requestsQuery.isLoading ? (
                <Skeleton className="h-40" />
              ) : requestsQuery.error ? (
                <Alert variant="destructive">
                  <AlertCircle className="h-4 w-4" />
                  <AlertTitle>Failed to load request logs</AlertTitle>
                  <AlertDescription>
                    {requestsQuery.error instanceof Error
                      ? requestsQuery.error.message
                      : "Unknown error."}
                  </AlertDescription>
                </Alert>
              ) : !requestsQuery.data || requestsQuery.data.length === 0 ? (
                <p className="py-8 text-center text-sm text-muted-foreground">
                  No requests recorded yet.
                </p>
              ) : (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Request ID</TableHead>
                      <TableHead>Model / Provider</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead>Latency</TableHead>
                      <TableHead>Tokens</TableHead>
                      <TableHead>Cost</TableHead>
                      <TableHead>Started At</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {requestsQuery.data.map((r) => (
                      <TableRow key={r.id}>
                        <TableCell className="font-mono text-xs">
                          {r.request_id}
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          <div>{r.requested_model ?? "—"}</div>
                          {r.provider_slug && (
                            <div className="text-[11px] text-muted-foreground">
                              → {r.provider_slug}/{r.model_identifier ?? "—"}
                            </div>
                          )}
                        </TableCell>
                        <TableCell>
                          <Badge variant={statusVariant(r.status)}>
                            {r.status}
                          </Badge>
                          {r.error_code && (
                            <div className="mt-0.5 font-mono text-[10px] text-red-300">
                              {r.error_code}
                            </div>
                          )}
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          {r.duration_ms !== null ? `${r.duration_ms} ms` : "—"}
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          {formatNumber(r.total_tokens)}
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          {r.cost_amount && r.currency
                            ? `${r.currency} ${r.cost_amount}`
                            : "—"}
                        </TableCell>
                        <TableCell className="text-xs text-muted-foreground">
                          {formatTimestamp(r.started_at)}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </CardContent>
          </Card>
        </TabsContent>

        <TabsContent value="audit">
          <Card>
            <CardHeader className="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
              <div>
                <CardTitle>Administrative Audit Trail</CardTitle>
                <CardDescription>
                  Immutable record of administrative mutations and security
                  events (AC-029).
                </CardDescription>
              </div>
              {canReadAudits && (
                <Input
                  className="w-60 font-mono text-xs"
                  placeholder="Filter action (e.g. api_key.create)"
                  value={auditActionFilter}
                  onChange={(e) => setAuditActionFilter(e.target.value)}
                />
              )}
            </CardHeader>
            <CardContent>
              {!canReadAudits ? (
                <Alert variant="warning">
                  <Lock className="h-4 w-4" />
                  <AlertTitle>Restricted to Authorized Roles</AlertTitle>
                  <AlertDescription>
                    Viewing audit logs requires <code>audit_logs:read</code>{" "}
                    (System Admin, Org Admin, or Viewer). Enforced on backend.
                  </AlertDescription>
                </Alert>
              ) : auditsQuery.isLoading ? (
                <Skeleton className="h-40" />
              ) : auditsQuery.error ? (
                <Alert variant="destructive">
                  <AlertCircle className="h-4 w-4" />
                  <AlertTitle>Failed to load audit logs</AlertTitle>
                  <AlertDescription>
                    {auditsQuery.error instanceof Error
                      ? auditsQuery.error.message
                      : "Unknown error."}
                  </AlertDescription>
                </Alert>
              ) : !auditsQuery.data || auditsQuery.data.length === 0 ? (
                <p className="py-8 text-center text-sm text-muted-foreground">
                  No audit entries found.
                </p>
              ) : (
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Action</TableHead>
                      <TableHead>Resource</TableHead>
                      <TableHead>IP Address</TableHead>
                      <TableHead>Redacted Metadata</TableHead>
                      <TableHead>Timestamp</TableHead>
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {auditsQuery.data.map((a) => (
                      <TableRow key={a.id}>
                        <TableCell>
                          <Badge variant="info" className="font-mono text-[11px]">
                            {a.action}
                          </Badge>
                        </TableCell>
                        <TableCell className="font-mono text-xs">
                          <div>{a.resource_type}</div>
                          {a.resource_id && (
                            <div className="text-[10px] text-muted-foreground">
                              {a.resource_id}
                            </div>
                          )}
                        </TableCell>
                        <TableCell className="font-mono text-xs text-muted-foreground">
                          {a.ip_address ?? "—"}
                        </TableCell>
                        <TableCell className="max-w-md truncate font-mono text-[11px] text-muted-foreground">
                          {JSON.stringify(a.metadata)}
                        </TableCell>
                        <TableCell className="text-xs text-muted-foreground">
                          {formatTimestamp(a.created_at)}
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              )}
            </CardContent>
          </Card>
        </TabsContent>
      </Tabs>
    </div>
  );
}
