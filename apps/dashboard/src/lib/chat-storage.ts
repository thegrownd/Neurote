import type { PlaygroundResponseMeta } from "@/lib/api";
import type { AgentRiskLevel } from "@/lib/desktop-api";

export interface ToolStepTrace {
  id: string;
  toolName: string;
  target: string;
  summary: string;
  details?: string;
  risk: AgentRiskLevel;
  autoApproved: boolean;
  status: "running" | "done" | "error" | "denied";
  outputPreview?: string;
}

export interface ChatTurn {
  id: string;
  role: "user" | "assistant";
  content: string;
  createdAt: string;
  meta?: PlaygroundResponseMeta;
  toolSteps?: ToolStepTrace[];
  usedUniversalProtocol?: boolean;
  protocolNotice?: string;
}

export interface ChatThread {
  id: string;
  title: string;
  model?: string;
  createdAt: string;
  updatedAt: string;
  turns: ChatTurn[];
}

export interface StoredChatHistoryState {
  version: number;
  save_history: boolean;
  active_thread_id: string | null;
  threads: ChatThread[];
}

export const MAX_CHAT_THREADS = 50;

export function makeThreadTitle(firstUserText: string): string {
  const cleaned = firstUserText.replace(/\s+/g, " ").trim();
  if (!cleaned) return "Percakapan Baru";
  return cleaned.length > 48 ? `${cleaned.slice(0, 48)}...` : cleaned;
}

export function normalizeThreads(raw: unknown): ChatThread[] {
  if (!Array.isArray(raw)) return [];
  const valid: ChatThread[] = [];
  for (const item of raw) {
    if (!item || typeof item !== "object") continue;
    const obj = item as Record<string, unknown>;
    if (typeof obj.id !== "string" || !Array.isArray(obj.turns)) continue;
    const turns: ChatTurn[] = [];
    for (const rawTurn of obj.turns) {
      if (!rawTurn || typeof rawTurn !== "object") continue;
      const t = rawTurn as Record<string, unknown>;
      if (
        typeof t.id === "string" &&
        (t.role === "user" || t.role === "assistant") &&
        typeof t.content === "string"
      ) {
        turns.push({
          id: t.id,
          role: t.role,
          content: t.content,
          createdAt:
            typeof t.createdAt === "string"
              ? t.createdAt
              : new Date().toISOString(),
          meta: (t.meta as PlaygroundResponseMeta | undefined) ?? undefined,
          toolSteps: Array.isArray(t.toolSteps)
            ? (t.toolSteps as ToolStepTrace[])
            : undefined,
          usedUniversalProtocol:
            typeof t.usedUniversalProtocol === "boolean"
              ? t.usedUniversalProtocol
              : undefined,
          protocolNotice:
            typeof t.protocolNotice === "string" ? t.protocolNotice : undefined,
        });
      }
    }
    valid.push({
      id: obj.id,
      title:
        typeof obj.title === "string" && obj.title.trim()
          ? obj.title
          : makeThreadTitle(
              turns.find((t) => t.role === "user")?.content ?? "",
            ),
      model: typeof obj.model === "string" ? obj.model : undefined,
      createdAt:
        typeof obj.createdAt === "string"
          ? obj.createdAt
          : new Date().toISOString(),
      updatedAt:
        typeof obj.updatedAt === "string"
          ? obj.updatedAt
          : new Date().toISOString(),
      turns,
    });
    if (valid.length >= MAX_CHAT_THREADS) break;
  }
  return valid;
}
