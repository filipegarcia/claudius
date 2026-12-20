"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { usePathname, useRouter, useSearchParams } from "next/navigation";
import Link from "next/link";
import { ArrowLeft, Check, Copy, Download, Edit2, FileJson, GitBranch, Play, Trash2 } from "lucide-react";
import type { SDKSessionInfo } from "@anthropic-ai/claude-agent-sdk";
import { SideNav } from "@/components/nav/SideNav";
import { TranscriptViewer } from "@/components/sessions/TranscriptViewer";
import { useSessionsHistory } from "@/lib/client/useSessionsHistory";
import { cn } from "@/lib/utils/cn";
import { readableSessionLabel } from "@/components/chat/SessionTabs";
import { pathSegment } from "@/lib/shared/route-params";
import type { HistoryMessage } from "@/lib/shared/history-message";

export default function SessionDetailPage() {
  // `/<workspaceId>/sessions/<id>`: from the pathname, not `useParams()`
  // (see lib/shared/route-params.ts).
  const id = pathSegment(usePathname(), 2) ?? "";
  const search = useSearchParams();
  const router = useRouter();
  const dir = search?.get("dir") || undefined;

  const { rename, fork, remove } = useSessionsHistory();

  const [info, setInfo] = useState<SDKSessionInfo | null>(null);
  const [messages, setMessages] = useState<HistoryMessage[]>([]);
  // Set when the server couldn't read the turns before the last compaction
  // and fell back to the post-compact chain.
  const [historyError, setHistoryError] = useState<string | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [renaming, setRenaming] = useState(false);
  const [titleDraft, setTitleDraft] = useState("");
  const [rewinding, setRewinding] = useState<string | null>(null);
  const [showRaw, setShowRaw] = useState(false);
  // CC 2.1.348 parity — "[Claude Code on the web] Added a Copy conversation
  // button". Export only downloads a file; Copy puts the same plain-text
  // transcript on the clipboard. "idle" | "copying" | "copied" | "failed".
  const [copyState, setCopyState] = useState<"idle" | "copying" | "copied" | "failed">("idle");
  const copyResetRef = useRef<number | null>(null);
  useEffect(() => () => {
    if (copyResetRef.current != null) window.clearTimeout(copyResetRef.current);
  }, []);

  const [reloadTrigger, setReloadTrigger] = useState(0);

  useEffect(() => {
    if (!id) return;
    const controller = new AbortController();
    const qs = dir ? `?dir=${encodeURIComponent(dir)}` : "";

    Promise.all([
      fetch(`/api/sessions/info/${id}${qs}`, { signal: controller.signal }),
      fetch(`/api/sessions/transcript/${id}${qs}`, { signal: controller.signal }),
    ])
      .then(async ([infoRes, txRes]) => {
        if (!infoRes.ok) throw new Error(`info: ${infoRes.status}`);
        if (!txRes.ok) throw new Error(`transcript: ${txRes.status}`);
        const meta = (await infoRes.json()) as SDKSessionInfo;
        const tx = (await txRes.json()) as { messages: HistoryMessage[]; historyError?: string };
        return { meta, tx };
      })
      .then(({ meta, tx }) => {
        setInfo(meta);
        setMessages(tx.messages ?? []);
        setHistoryError(tx.historyError ?? null);
        // Pre-fill from a trusted title source only — `claudiusTitle`
        // wins (set on every Claudius-side rename even when the SDK's
        // JSONL header write was deferred); `customTitle` is the SDK's
        // copy. `summary`/`firstPrompt` would put prompt text in the
        // rename input and tempt the user to "Save" it as the title.
        setTitleDraft(
          (meta as { claudiusTitle?: string }).claudiusTitle
            ?? meta.customTitle
            ?? "",
        );
        setError(null);
      })
      .catch((err: unknown) => {
        if (err instanceof DOMException && err.name === "AbortError") return;
        setError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => {
        if (!controller.signal.aborted) setLoading(false);
      });

    return () => controller.abort();
  }, [id, dir, reloadTrigger]);

  const load = useCallback(() => {
    setLoading(true);
    setReloadTrigger((n) => n + 1);
  }, []);

  const onRename = async () => {
    if (!titleDraft.trim()) return;
    const r = await rename(id, titleDraft.trim(), dir);
    if (r.ok) {
      setError(null);
      setRenaming(false);
      load();
    } else {
      // CC 2.1.314: a rename that can't be saved says why instead of
      // silently leaving the editor open.
      setError(`Rename failed: ${r.error}`);
    }
  };

  const onRewind = async (messageUuid: string) => {
    setRewinding(messageUuid);
    try {
      const newId = await fork(id, { upToMessageId: messageUuid, dir });
      if (newId) {
        router.push(`/?session=${newId}`);
      } else {
        setError("Fork failed");
      }
    } finally {
      setRewinding(null);
    }
  };

  const onResume = () => {
    router.push(`/?session=${id}`);
  };

  const exportUrl = `/api/sessions/export/${id}${dir ? `?dir=${encodeURIComponent(dir)}` : ""}`;

  const onCopyConversation = async () => {
    if (copyResetRef.current != null) window.clearTimeout(copyResetRef.current);
    setCopyState("copying");
    const fetchText = async () => {
      const r = await fetch(exportUrl);
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      return r.text();
    };
    // `ClipboardItem` with a promise keeps the click's user activation
    // while the transcript loads (Safari drops it across an `await` before
    // `writeText`); fall back to `writeText` where it's missing or the
    // browser refuses a promised value.
    const viaItem = async () => {
      const blob = fetchText().then((t) => new Blob([t], { type: "text/plain" }));
      await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
    };
    const viaText = async () => navigator.clipboard.writeText(await fetchText());
    try {
      if (!navigator.clipboard) throw new Error("clipboard unavailable");
      if (typeof ClipboardItem !== "undefined" && typeof navigator.clipboard.write === "function") {
        await viaItem().catch(viaText);
      } else {
        await viaText();
      }
      setCopyState("copied");
    } catch {
      setCopyState("failed");
    }
    copyResetRef.current = window.setTimeout(() => setCopyState("idle"), 1500);
  };

  const onForkFull = async () => {
    const newId = await fork(id, { dir });
    if (newId) {
      router.push(`/sessions/${newId}${dir ? `?dir=${encodeURIComponent(dir)}` : ""}`);
    } else {
      setError("Fork failed");
    }
  };

  const onDelete = async () => {
    if (!confirm("Delete this session permanently?")) return;
    const r = await remove(id, dir);
    if (r.ok) router.push("/sessions");
    else setError(`Delete failed: ${r.error}`);
  };

  return (
    <div className="flex h-full">
      <SideNav running={false} />
      <main className="flex h-full flex-1 flex-col overflow-hidden">
        <header className="flex h-9 shrink-0 items-center gap-3 border-b border-[var(--border)] bg-[var(--panel)] px-4 text-xs">
          <Link href="/sessions" className="flex items-center gap-1 text-[var(--muted)] hover:text-[var(--foreground)]">
            <ArrowLeft className="h-3.5 w-3.5" /> Sessions
          </Link>
          <span className="opacity-50">·</span>
          {!renaming ? (
            <>
              {/*
                Title precedence — see `app/sessions/page.tsx`:
                  1. claudiusTitle (our DB)
                  2. customTitle  (SDK JSONL)
                  3. "(untitled)"
                Never `summary`/`firstPrompt` — they're prompt text.
              */}
              <span className="truncate font-medium">
                {(info as { claudiusTitle?: string } | null)?.claudiusTitle
                  || info?.customTitle
                  || (info?.createdAt ? readableSessionLabel(info.createdAt) : "(untitled)")}
              </span>
              <button
                onClick={() => setRenaming(true)}
                title="Rename"
                className="rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel-2)] hover:text-[var(--foreground)]"
              >
                <Edit2 className="h-3 w-3" />
              </button>
            </>
          ) : (
            <>
              <input
                autoFocus
                value={titleDraft}
                onChange={(e) => setTitleDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") void onRename();
                  if (e.key === "Escape") setRenaming(false);
                }}
                className="rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 text-xs focus:border-[var(--accent)]/60 focus:outline-none"
              />
              <button onClick={onRename} className="text-[var(--accent)] hover:underline">
                Save
              </button>
              <button onClick={() => setRenaming(false)} className="text-[var(--muted)] hover:underline">
                Cancel
              </button>
            </>
          )}
          <span className="font-mono text-[10px] text-[var(--muted)]">{id.slice(0, 8)}</span>
          {error && (
            <span role="alert" data-testid="session-detail-error" className="text-red-400">
              {error}
            </span>
          )}
          {loading && <span className="text-[var(--muted)]">loading…</span>}
          <div className="ml-auto flex items-center gap-1">
            <button
              onClick={onResume}
              className={cn(
                "flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--accent)]/10 px-2 py-0.5 text-[var(--accent)]",
                "hover:bg-[var(--accent)]/20",
              )}
            >
              <Play className="h-3 w-3" /> Resume
            </button>
            <button
              onClick={onForkFull}
              className="flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 hover:bg-[var(--panel)]"
            >
              <GitBranch className="h-3 w-3" /> Fork
            </button>
            <button
              type="button"
              onClick={onCopyConversation}
              disabled={copyState === "copying"}
              data-testid="session-copy-conversation"
              title={
                copyState === "failed"
                  ? "Couldn't copy — the clipboard may be unavailable here (it needs https or localhost). Use Export to download it instead."
                  : "Copy the whole conversation as plain text (the same text Export downloads)"
              }
              className={cn(
                "flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 hover:bg-[var(--panel)]",
                copyState === "failed" && "border-red-500/30 text-red-300",
              )}
            >
              {copyState === "copied" ? <Check className="h-3 w-3 text-emerald-400" /> : <Copy className="h-3 w-3" />}
              <span aria-live="polite">
                {copyState === "copied"
                  ? "Copied"
                  : copyState === "failed"
                    ? "Couldn't copy"
                    : copyState === "copying"
                      ? "Copying…"
                      : "Copy"}
              </span>
            </button>
            <a
              href={exportUrl}
              className="flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 hover:bg-[var(--panel)]"
            >
              <Download className="h-3 w-3" /> Export
            </a>
            <button
              onClick={() => setShowRaw((s) => !s)}
              className={cn(
                "flex items-center gap-1 rounded-md border border-[var(--border)] px-2 py-0.5 hover:bg-[var(--panel)]",
                showRaw ? "bg-[var(--panel)]" : "bg-[var(--panel-2)]",
              )}
            >
              <FileJson className="h-3 w-3" /> {showRaw ? "Pretty" : "Raw"}
            </button>
            <button
              onClick={onDelete}
              className="flex items-center gap-1 rounded-md border border-red-500/30 bg-red-500/10 px-2 py-0.5 text-red-300 hover:bg-red-500/20"
            >
              <Trash2 className="h-3 w-3" /> Delete
            </button>
          </div>
        </header>

        {info && (
          <div className="flex flex-wrap items-center gap-3 border-b border-[var(--border)] bg-[var(--panel)]/40 px-4 py-2 text-[11px] text-[var(--muted)]">
            {info.cwd && <span className="font-mono">{info.cwd}</span>}
            {info.gitBranch && <span className="font-mono">branch: {info.gitBranch}</span>}
            {info.createdAt && <span>created {new Date(info.createdAt).toLocaleString()}</span>}
            <span>updated {new Date(info.lastModified).toLocaleString()}</span>
            <span>{messages.length} messages</span>
          </div>
        )}
        {historyError && (
          <div
            role="status"
            data-testid="session-history-partial"
            title={historyError}
            className="border-b border-[var(--border)] bg-amber-500/10 px-4 py-1.5 text-[11px] text-amber-300"
          >
            Showing only the messages since the last compaction. The earlier ones couldn&apos;t be read.
          </div>
        )}

        <div className="flex-1 overflow-y-auto scroll-thin">
          {showRaw ? (
            <pre className="mx-auto w-full max-w-4xl px-4 py-6 font-mono text-[10.5px] leading-4 text-[var(--muted)] whitespace-pre">
              {messages.map((m) => JSON.stringify(m)).join("\n")}
            </pre>
          ) : (
            <TranscriptViewer messages={messages} onRewind={onRewind} rewinding={rewinding} />
          )}
        </div>
      </main>
    </div>
  );
}
