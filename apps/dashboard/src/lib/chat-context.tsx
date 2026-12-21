import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import {
  ApiRequestError,
  executePlaygroundChat,
  type PlaygroundResponseMeta,
} from "@/lib/api";
import { useAuth } from "@/lib/auth-context";
import {
  makeThreadTitle,
  MAX_CHAT_THREADS,
  normalizeThreads,
  type ChatThread,
  type ChatTurn,
  type StoredChatHistoryState,
  type ToolStepTrace,
} from "@/lib/chat-storage";
import {
  cancelDesktopAgentRun,
  clearDesktopChats,
  fetchDesktopAgentStatus,
  fetchDesktopChats,
  fetchDesktopInfo,
  pickDesktopAgentWorkspace,
  respondDesktopAgentApproval,
  saveDesktopChats,
  startDesktopAgentRun,
  streamDesktopAgentEvents,
  updateDesktopAgentConfig,
  type AgentRiskLevel,
  type DesktopAgentStatus,
} from "@/lib/desktop-api";
import { toFriendlyError, type FriendlyError } from "@/lib/friendly-errors";

export type { ChatThread, ChatTurn, ToolStepTrace };

export interface PendingApprovalItem {
  runId: string;
  threadId: string;
  approvalId: string;
  toolName: string;
  target: string;
  summary: string;
  details?: string;
  risk: AgentRiskLevel;
}

export interface ThinkingStatus {
  step: number;
  maxSteps: number;
  universalMode: boolean;
}

interface ChatSessionContextValue {
  // Multi-thread persistent history
  threads: ChatThread[];
  activeThreadId: string | null;
  activeThread: ChatThread | null;
  turns: ChatTurn[];
  saveHistory: boolean;
  setSaveHistory: (enabled: boolean) => void;
  selectThread: (threadId: string) => void;
  createNewThread: () => void;
  deleteThread: (threadId: string) => void;
  clearActiveThread: () => void;
  clearAllHistory: () => Promise<void>;

  // Persisted playground parameters (never reset on page switch)
  selectedModel: string;
  setSelectedModel: (model: string) => void;
  selectedPolicy: string;
  setSelectedPolicy: (policy: string) => void;
  systemPrompt: string;
  setSystemPrompt: (prompt: string) => void;
  temperature: string;
  setTemperature: (temp: string) => void;
  maxTokens: string;
  setMaxTokens: (tokens: string) => void;
  streamEnabled: boolean;
  setStreamEnabled: (enabled: boolean) => void;
  allowFallback: boolean;
  setAllowFallback: (enabled: boolean) => void;

  // Desktop Local AI Agent controls
  isDesktop: boolean;
  agentEnabled: boolean;
  setAgentEnabled: (enabled: boolean) => void;
  agentStatus: DesktopAgentStatus | null;
  isPickingWorkspace: boolean;
  pickWorkspaceFolder: () => Promise<void>;
  setWorkspacePath: (path: string) => Promise<void>;
  setApprovalMode: (mode: "ask" | "auto-read-only" | "auto-all") => Promise<void>;

  // Live execution state (persists while navigating across pages!)
  isSending: boolean;
  thinkingStatus: ThinkingStatus | null;
  pendingApproval: PendingApprovalItem | null;
  isSubmittingApproval: boolean;
  errorInfo: FriendlyError | null;
  setErrorInfo: (err: FriendlyError | null) => void;
  lastMeta: PlaygroundResponseMeta | null;
  sendMessage: (params: {
    text: string;
    model: string;
    effectiveStream: boolean;
  }) => Promise<void>;
  approvePendingTool: (
    decision: "approve" | "deny",
    reason?: string,
  ) => Promise<void>;
  stopActiveRun: () => void;
}

const ChatSessionContext = createContext<ChatSessionContextValue | null>(null);

const DEFAULT_SYSTEM_PROMPT =
  "You are a helpful, concise AI assistant routed through NEUROUTE.";
const AGENT_ENABLED_STORAGE_KEY = "neuroute_desktop_agent_enabled_v1";

function browserStorageKey(userId: string): string {
  return `neuroute_chat_history_v1_${userId}`;
}

function readBrowserChats(userId: string): StoredChatHistoryState | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.localStorage.getItem(browserStorageKey(userId));
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<StoredChatHistoryState>;
    return {
      version: 1,
      save_history: parsed.save_history !== false,
      active_thread_id:
        typeof parsed.active_thread_id === "string"
          ? parsed.active_thread_id
          : null,
      threads: normalizeThreads(parsed.threads),
    };
  } catch {
    return null;
  }
}

function writeBrowserChats(userId: string, state: StoredChatHistoryState): void {
  if (typeof window === "undefined") return;
  try {
    if (!state.save_history) {
      window.localStorage.setItem(
        browserStorageKey(userId),
        JSON.stringify({
          version: 1,
          save_history: false,
          active_thread_id: null,
          threads: [],
        }),
      );
      return;
    }
    window.localStorage.setItem(
      browserStorageKey(userId),
      JSON.stringify({
        ...state,
        threads: state.threads.slice(0, MAX_CHAT_THREADS),
      }),
    );
  } catch {
    // Ignore browser quota / privacy mode failures cleanly
  }
}

function readStoredAgentEnabled(): boolean {
  if (typeof window === "undefined") return true;
  try {
    const val = window.localStorage.getItem(AGENT_ENABLED_STORAGE_KEY);
    return val === "false" ? false : true;
  } catch {
    return true;
  }
}

export function ChatSessionProvider({
  children,
}: {
  children: React.ReactNode;
}) {
  const { isAuthenticated, principal } = useAuth();
  const userId = principal?.actor_user_id ?? "anonymous";

  const [threads, setThreads] = useState<ChatThread[]>([]);
  const [activeThreadId, setActiveThreadId] = useState<string | null>(null);
  const [saveHistory, setSaveHistoryState] = useState<boolean>(true);
  const [hydrated, setHydrated] = useState<boolean>(false);

  const [selectedModel, setSelectedModel] = useState("");
  const [selectedPolicy, setSelectedPolicy] = useState("");
  const [systemPrompt, setSystemPrompt] = useState(DEFAULT_SYSTEM_PROMPT);
  const [temperature, setTemperature] = useState("0.7");
  const [maxTokens, setMaxTokens] = useState("1024");
  const [streamEnabled, setStreamEnabled] = useState(true);
  const [allowFallback, setAllowFallback] = useState(true);

  const [isDesktop, setIsDesktop] = useState(false);
  const [agentEnabled, setAgentEnabledState] = useState<boolean>(
    readStoredAgentEnabled,
  );
  const [agentStatus, setAgentStatus] = useState<DesktopAgentStatus | null>(
    null,
  );
  const [isPickingWorkspace, setIsPickingWorkspace] = useState(false);

  const [isSending, setIsSending] = useState(false);
  const [thinkingStatus, setThinkingStatus] = useState<ThinkingStatus | null>(
    null,
  );
  const [pendingApproval, setPendingApproval] =
    useState<PendingApprovalItem | null>(null);
  const [isSubmittingApproval, setIsSubmittingApproval] = useState(false);
  const [errorInfo, setErrorInfo] = useState<FriendlyError | null>(null);
  const [lastMeta, setLastMeta] = useState<PlaygroundResponseMeta | null>(null);

  const abortRef = useRef<AbortController | null>(null);
  const activeRunIdRef = useRef<string | null>(null);
  const threadsRef = useRef<ChatThread[]>(threads);
  threadsRef.current = threads;

  // Hydrate desktop capabilities & persisted chat history once authenticated
  useEffect(() => {
    if (!isAuthenticated) {
      setHydrated(false);
      return;
    }

    let cancelled = false;
    const loadAll = async () => {
      const desktopInfo = await fetchDesktopInfo();
      if (cancelled) return;
      const desktopActive = Boolean(desktopInfo?.is_desktop);
      setIsDesktop(desktopActive);

      if (desktopActive) {
        const [status, diskStore] = await Promise.all([
          fetchDesktopAgentStatus(),
          fetchDesktopChats(),
        ]);
        if (cancelled) return;
        if (status) {
          setAgentStatus(status);
        }
        const browserFallback = readBrowserChats(userId);
        const diskThreads = normalizeThreads(diskStore?.threads);
        if (diskStore && (diskThreads.length > 0 || !diskStore.save_history)) {
          setSaveHistoryState(diskStore.save_history);
          setThreads(diskThreads);
          const candidateId = diskStore.active_thread_id ?? null;
          setActiveThreadId(
            candidateId && diskThreads.some((t) => t.id === candidateId)
              ? candidateId
              : (diskThreads[0]?.id ?? null),
          );
        } else if (browserFallback) {
          setSaveHistoryState(browserFallback.save_history);
          setThreads(browserFallback.threads);
          setActiveThreadId(
            browserFallback.active_thread_id ??
              browserFallback.threads[0]?.id ??
              null,
          );
        }
      } else {
        const stored = readBrowserChats(userId);
        if (stored) {
          setSaveHistoryState(stored.save_history);
          setThreads(stored.threads);
          setActiveThreadId(
            stored.active_thread_id &&
              stored.threads.some((t) => t.id === stored.active_thread_id)
              ? stored.active_thread_id
              : (stored.threads[0]?.id ?? null),
          );
        }
      }
      if (!cancelled) {
        setHydrated(true);
      }
    };

    void loadAll();
    return () => {
      cancelled = true;
    };
  }, [isAuthenticated, userId]);

  // Debounced persistence whenever threads/activeThreadId/saveHistory changes
  useEffect(() => {
    if (!isAuthenticated || !hydrated) return;

    const timer = window.setTimeout(() => {
      const payload: StoredChatHistoryState = {
        version: 1,
        save_history: saveHistory,
        active_thread_id: saveHistory ? activeThreadId : null,
        threads: saveHistory ? threads.slice(0, MAX_CHAT_THREADS) : [],
      };
      writeBrowserChats(userId, payload);
      if (isDesktop) {
        void saveDesktopChats(payload).catch(() => {
          // Non-fatal background sync error
        });
      }
    }, 350);

    return () => window.clearTimeout(timer);
  }, [threads, activeThreadId, saveHistory, isDesktop, isAuthenticated, hydrated, userId]);

  const setAgentEnabled = useCallback((enabled: boolean) => {
    setAgentEnabledState(enabled);
    try {
      window.localStorage.setItem(
        AGENT_ENABLED_STORAGE_KEY,
        enabled ? "true" : "false",
      );
    } catch {
      // ignore
    }
  }, []);

  const setSaveHistory = useCallback(
    (enabled: boolean) => {
      setSaveHistoryState(enabled);
      if (!enabled) {
        writeBrowserChats(userId, {
          version: 1,
          save_history: false,
          active_thread_id: null,
          threads: [],
        });
        if (isDesktop) {
          void saveDesktopChats({
            version: 1,
            save_history: false,
            active_thread_id: null,
            threads: [],
          }).catch(() => {});
        }
      }
    },
    [isDesktop, userId],
  );

  const activeThread = useMemo(
    () => threads.find((t) => t.id === activeThreadId) ?? null,
    [threads, activeThreadId],
  );

  const turns = useMemo(() => activeThread?.turns ?? [], [activeThread]);

  const selectThread = useCallback((threadId: string) => {
    setActiveThreadId(threadId);
    setErrorInfo(null);
    const found = threadsRef.current.find((t) => t.id === threadId);
    if (found?.model) {
      setSelectedModel(found.model);
    }
    const lastAssistantWithMeta = found?.turns
      .slice()
      .reverse()
      .find((t) => t.meta);
    setLastMeta(lastAssistantWithMeta?.meta ?? null);
  }, []);

  const createNewThread = useCallback(() => {
    setActiveThreadId(null);
    setErrorInfo(null);
    setLastMeta(null);
  }, []);

  const deleteThread = useCallback(
    (threadId: string) => {
      setThreads((prev) => {
        const next = prev.filter((t) => t.id !== threadId);
        if (activeThreadId === threadId) {
          setActiveThreadId(next[0]?.id ?? null);
          setLastMeta(null);
        }
        return next;
      });
    },
    [activeThreadId],
  );

  const clearActiveThread = useCallback(() => {
    if (!activeThreadId) {
      setLastMeta(null);
      setErrorInfo(null);
      return;
    }
    deleteThread(activeThreadId);
    setErrorInfo(null);
  }, [activeThreadId, deleteThread]);

  const clearAllHistory = useCallback(async () => {
    setThreads([]);
    setActiveThreadId(null);
    setLastMeta(null);
    setErrorInfo(null);
    writeBrowserChats(userId, {
      version: 1,
      save_history: saveHistory,
      active_thread_id: null,
      threads: [],
    });
    if (isDesktop) {
      try {
        await clearDesktopChats();
      } catch {
        // ignore
      }
    }
  }, [isDesktop, saveHistory, userId]);

  const pickWorkspaceFolder = useCallback(async () => {
    if (!isDesktop || isPickingWorkspace) return;
    setIsPickingWorkspace(true);
    try {
      const res = await pickDesktopAgentWorkspace();
      setAgentStatus(res.status);
    } catch (err) {
      setErrorInfo(toFriendlyError(err));
    } finally {
      setIsPickingWorkspace(false);
    }
  }, [isDesktop, isPickingWorkspace]);

  const setWorkspacePath = useCallback(
    async (path: string) => {
      if (!isDesktop) return;
      try {
        const updated = await updateDesktopAgentConfig({
          workspace_root: path,
        });
        setAgentStatus(updated);
      } catch (err) {
        setErrorInfo(toFriendlyError(err));
      }
    },
    [isDesktop],
  );

  const setApprovalMode = useCallback(
    async (mode: "ask" | "auto-read-only" | "auto-all") => {
      if (!isDesktop) return;
      try {
        const updated = await updateDesktopAgentConfig({
          approval_mode: mode,
        });
        setAgentStatus(updated);
      } catch (err) {
        setErrorInfo(toFriendlyError(err));
      }
    },
    [isDesktop],
  );

  const updateTurnInThread = useCallback(
    (
      threadId: string,
      turnId: string,
      updater: (turn: ChatTurn) => ChatTurn,
    ) => {
      const now = new Date().toISOString();
      setThreads((prev) =>
        prev.map((thread) =>
          thread.id === threadId
            ? {
                ...thread,
                updatedAt: now,
                turns: thread.turns.map((turn) =>
                  turn.id === turnId ? updater(turn) : turn,
                ),
              }
            : thread,
        ),
      );
    },
    [],
  );

  const sendMessage = useCallback(
    async ({
      text,
      model,
      effectiveStream,
    }: {
      text: string;
      model: string;
      effectiveStream: boolean;
    }) => {
      setErrorInfo(null);
      const trimmed = text.trim();
      if (!trimmed || !model || isSending) return;

      const now = new Date().toISOString();
      const userTurn: ChatTurn = {
        id: `u-${Date.now()}`,
        role: "user",
        content: trimmed,
        createdAt: now,
      };
      const assistantId = `a-${Date.now() + 1}`;
      const assistantPlaceholder: ChatTurn = {
        id: assistantId,
        role: "assistant",
        content: "",
        createdAt: now,
        toolSteps: [],
      };

      // Resolve or create the target thread
      let targetThreadId = activeThreadId;
      let priorTurns: ChatTurn[] = [];
      if (targetThreadId) {
        const existing = threadsRef.current.find((t) => t.id === targetThreadId);
        if (existing) {
          priorTurns = existing.turns;
          setThreads((prev) => {
            const updated = prev.map((t) =>
              t.id === targetThreadId
                ? {
                    ...t,
                    title:
                      t.turns.length === 0 ? makeThreadTitle(trimmed) : t.title,
                    model,
                    updatedAt: now,
                    turns: [...t.turns, userTurn, assistantPlaceholder],
                  }
                : t,
            );
            // Move active thread to top of history list
            const target = updated.find((t) => t.id === targetThreadId);
            const rest = updated.filter((t) => t.id !== targetThreadId);
            return target ? [target, ...rest] : updated;
          });
        } else {
          targetThreadId = null;
        }
      }

      if (!targetThreadId) {
        targetThreadId = `chat-${Date.now()}`;
        const newThread: ChatThread = {
          id: targetThreadId,
          title: makeThreadTitle(trimmed),
          model,
          createdAt: now,
          updatedAt: now,
          turns: [userTurn, assistantPlaceholder],
        };
        setThreads((prev) => [newThread, ...prev].slice(0, MAX_CHAT_THREADS));
        setActiveThreadId(targetThreadId);
      }

      const resolvedThreadId = targetThreadId;
      setIsSending(true);
      setPendingApproval(null);

      const controller = new AbortController();
      abortRef.current = controller;

      const parsedTemp = Number.parseFloat(temperature);
      const parsedMax = Number.parseInt(maxTokens, 10);

      // Path A: NEUROUTE Desktop Local AI Agent (7 local skills + Universal Cloud Fallback!)
      if (isDesktop && agentEnabled) {
        try {
          setThinkingStatus({ step: 1, maxSteps: 15, universalMode: false });
          const started = await startDesktopAgentRun({
            model,
            prompt: trimmed,
            history: priorTurns.map((t) => ({
              role: t.role,
              content: t.content,
            })),
            routing_policy: selectedPolicy || undefined,
            allow_fallback: allowFallback,
            temperature: Number.isFinite(parsedTemp) ? parsedTemp : undefined,
            max_tokens:
              Number.isFinite(parsedMax) && parsedMax > 0
                ? parsedMax
                : undefined,
            system_prompt:
              systemPrompt.trim() && systemPrompt.trim() !== DEFAULT_SYSTEM_PROMPT
                ? systemPrompt.trim()
                : undefined,
            workspace_root: agentStatus?.workspace_root,
            approval_mode: agentStatus?.approval_mode,
            universal_fallback: true,
          });

          activeRunIdRef.current = started.run_id;
          let latestStepId = "";

          await streamDesktopAgentEvents(started.run_id, {
            signal: controller.signal,
            onEvent: (ev) => {
              switch (ev.type) {
                case "thinking":
                  setThinkingStatus({
                    step: ev.step,
                    maxSteps: ev.max_steps,
                    universalMode: ev.universal_mode,
                  });
                  break;
                case "protocol_switched":
                  updateTurnInThread(resolvedThreadId, assistantId, (turn) => ({
                    ...turn,
                    usedUniversalProtocol: true,
                    protocolNotice: ev.reason,
                  }));
                  break;
                case "turn_meta":
                  setLastMeta({
                    requestId: ev.request_id,
                    providerSlug: ev.provider,
                    actualModel: ev.model,
                    modelSubstituted: ev.model_substituted,
                    latencyMs: 0,
                    usage: ev.usage ?? undefined,
                  });
                  break;
                case "approval_required":
                  setPendingApproval({
                    runId: started.run_id,
                    threadId: resolvedThreadId,
                    approvalId: ev.approval_id,
                    toolName: ev.tool_name,
                    target: ev.target,
                    summary: ev.summary,
                    details: ev.details ?? undefined,
                    risk: ev.risk,
                  });
                  break;
                case "tool_started":
                  latestStepId = ev.step_id;
                  setPendingApproval(null);
                  updateTurnInThread(resolvedThreadId, assistantId, (turn) => ({
                    ...turn,
                    toolSteps: [
                      ...(turn.toolSteps ?? []),
                      {
                        id: ev.step_id,
                        toolName: ev.tool_name,
                        target: ev.target,
                        summary: ev.summary,
                        details: ev.details ?? undefined,
                        risk: ev.risk,
                        autoApproved: ev.auto_approved,
                        status: "running",
                      },
                    ],
                  }));
                  break;
                case "tool_finished":
                  setPendingApproval(null);
                  updateTurnInThread(resolvedThreadId, assistantId, (turn) => {
                    const existing = turn.toolSteps ?? [];
                    const idx = existing.findIndex((s) => s.id === ev.step_id);
                    const isDenied = ev.output_preview
                      .toLowerCase()
                      .includes("user denied");
                    const nextStatus: ToolStepTrace["status"] = isDenied
                      ? "denied"
                      : ev.is_error
                        ? "error"
                        : "done";

                    if (idx >= 0) {
                      const next = existing.slice();
                      next[idx] = {
                        ...next[idx],
                        status: nextStatus,
                        outputPreview: ev.output_preview,
                      };
                      return { ...turn, toolSteps: next };
                    }
                    // Tool was denied before `tool_started`
                    return {
                      ...turn,
                      toolSteps: [
                        ...existing,
                        {
                          id: ev.step_id || latestStepId || `step-${Date.now()}`,
                          toolName: ev.tool_name,
                          target: ev.target,
                          summary: `Aksi '${ev.tool_name}' ditolak pengguna`,
                          risk: "run_command",
                          autoApproved: false,
                          status: nextStatus,
                          outputPreview: ev.output_preview,
                        },
                      ],
                    };
                  });
                  break;
                case "completed": {
                  const finalMeta: PlaygroundResponseMeta = {
                    requestId: ev.request_id,
                    providerSlug: ev.provider,
                    actualModel: ev.model,
                    modelSubstituted: ev.model_substituted,
                    latencyMs: ev.latency_ms,
                    usage: ev.usage ?? undefined,
                  };
                  setLastMeta(finalMeta);
                  setPendingApproval(null);
                  setThinkingStatus(null);
                  updateTurnInThread(resolvedThreadId, assistantId, (turn) => ({
                    ...turn,
                    content:
                      ev.final_answer ||
                      "(AI selesai menjalankan langkah tanpa teks tambahan.)",
                    usedUniversalProtocol: ev.used_universal_protocol,
                    meta: finalMeta,
                  }));
                  break;
                }
                case "failed":
                  setPendingApproval(null);
                  setThinkingStatus(null);
                  setErrorInfo(
                    toFriendlyError(
                      new ApiRequestError({
                        status: 500,
                        code: ev.code,
                        message: ev.message,
                        requestId: ev.request_id ?? undefined,
                      }),
                    ),
                  );
                  setThreads((prev) =>
                    prev.map((thread) =>
                      thread.id === resolvedThreadId
                        ? {
                            ...thread,
                            turns: thread.turns.filter(
                              (item) =>
                                item.id !== assistantId ||
                                item.content.length > 0 ||
                                (item.toolSteps?.length ?? 0) > 0,
                            ),
                          }
                        : thread,
                    ),
                  );
                  break;
                case "cancelled":
                  setPendingApproval(null);
                  setThinkingStatus(null);
                  setErrorInfo({
                    title: "Dibatalkan",
                    message: ev.message,
                  });
                  break;
              }
            },
          });
        } catch (err) {
          if (err instanceof DOMException && err.name === "AbortError") {
            setErrorInfo({
              title: "Dibatalkan",
              message: "Sesi agen lokal dibatalkan oleh pengguna.",
            });
          } else {
            setErrorInfo(toFriendlyError(err));
          }
          setThreads((prev) =>
            prev.map((thread) =>
              thread.id === resolvedThreadId
                ? {
                    ...thread,
                    turns: thread.turns.filter(
                      (item) =>
                        item.id !== assistantId ||
                        item.content.length > 0 ||
                        (item.toolSteps?.length ?? 0) > 0,
                    ),
                  }
                : thread,
            ),
          );
        } finally {
          activeRunIdRef.current = null;
          abortRef.current = null;
          setPendingApproval(null);
          setThinkingStatus(null);
          setIsSending(false);
        }
        return;
      }

      // Path B: Standard Playground Chat (Web Dashboard or Desktop with Akses Laptop OFF)
      const messages: Array<{
        role: "system" | "user" | "assistant";
        content: string;
      }> = [];
      if (systemPrompt.trim()) {
        messages.push({ role: "system", content: systemPrompt.trim() });
      }
      for (const t of [...priorTurns, userTurn]) {
        messages.push({ role: t.role, content: t.content });
      }

      try {
        const result = await executePlaygroundChat(
          {
            model,
            messages,
            temperature: Number.isFinite(parsedTemp) ? parsedTemp : undefined,
            max_tokens:
              Number.isFinite(parsedMax) && parsedMax > 0
                ? parsedMax
                : undefined,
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
              updateTurnInThread(resolvedThreadId, assistantId, (turn) => ({
                ...turn,
                content: turn.content + delta,
              }));
            },
          },
        );

        setLastMeta(result.meta);
        updateTurnInThread(resolvedThreadId, assistantId, (turn) => ({
          ...turn,
          content: result.content || turn.content,
          meta: result.meta,
        }));
      } catch (err) {
        if (err instanceof DOMException && err.name === "AbortError") {
          setErrorInfo({
            title: "Dibatalkan",
            message: "Streaming dibatalkan oleh pengguna.",
          });
        } else {
          setErrorInfo(toFriendlyError(err));
        }
        setThreads((prev) =>
          prev.map((thread) =>
            thread.id === resolvedThreadId
              ? {
                  ...thread,
                  turns: thread.turns.filter(
                    (item) => item.id !== assistantId || item.content.length > 0,
                  ),
                }
              : thread,
          ),
        );
      } finally {
        abortRef.current = null;
        setIsSending(false);
      }
    },
    [
      activeThreadId,
      agentEnabled,
      agentStatus?.approval_mode,
      agentStatus?.workspace_root,
      allowFallback,
      isDesktop,
      isSending,
      maxTokens,
      selectedPolicy,
      systemPrompt,
      temperature,
      updateTurnInThread,
    ],
  );

  const approvePendingTool = useCallback(
    async (decision: "approve" | "deny", reason?: string) => {
      if (!pendingApproval || isSubmittingApproval) return;
      setIsSubmittingApproval(true);
      try {
        await respondDesktopAgentApproval(pendingApproval.runId, {
          approval_id: pendingApproval.approvalId,
          decision,
          reason,
        });
        setPendingApproval(null);
      } catch (err) {
        setErrorInfo(toFriendlyError(err));
      } finally {
        setIsSubmittingApproval(false);
      }
    },
    [isSubmittingApproval, pendingApproval],
  );

  const stopActiveRun = useCallback(() => {
    const runId = activeRunIdRef.current;
    if (runId) {
      void cancelDesktopAgentRun(runId);
    }
    abortRef.current?.abort();
  }, []);

  const value: ChatSessionContextValue = {
    threads,
    activeThreadId,
    activeThread,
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
    setErrorInfo,
    lastMeta,
    sendMessage,
    approvePendingTool,
    stopActiveRun,
  };

  return (
    <ChatSessionContext.Provider value={value}>
      {children}
    </ChatSessionContext.Provider>
  );
}

// eslint-disable-next-line react-refresh/only-export-components
export function useChatSession(): ChatSessionContextValue {
  const ctx = useContext(ChatSessionContext);
  if (!ctx) {
    throw new Error(
      "useChatSession must be used inside <ChatSessionProvider>.",
    );
  }
  return ctx;
}
