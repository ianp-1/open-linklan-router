import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useCallback, useEffect, useRef, useState } from "react";
import { useSearch } from "wouter";
import { routerApi } from "@/api/client";
import type { ConfirmPrompt, SmsThreadsResponse } from "@/api/types";
import { SmsConversationList } from "@/components/cellular/SmsConversationList";
import { SmsForwardingSection } from "@/components/cellular/SmsForwardingSection";
import { SmsThreadPane } from "@/components/cellular/SmsThreadPane";
import { useApiMutation } from "@/hooks/useApiMutation";

export function applySmsDelete(
  prev: SmsThreadsResponse,
  vars: { id?: string; thread_id?: string },
): SmsThreadsResponse {
  const threads = prev.threads
    .filter((t) => (vars.thread_id ? t.thread_id !== vars.thread_id : true))
    .map((t) => {
      if (!vars.id) return t;
      const messages = t.messages.filter((m) => m.id !== vars.id);
      if (messages.length === t.messages.length) return t;
      return {
        ...t,
        messages,
        unread_count: messages.filter((m) => m.unread).length,
        latest_otp_code: [...messages].reverse().find((m) => m.otp_code)?.otp_code ?? null,
        last_message_at: messages.at(-1)?.timestamp ?? t.last_message_at,
      };
    })
    .filter((t) => t.messages.length > 0);
  return { total_unread: threads.reduce((acc, t) => acc + t.unread_count, 0), threads };
}

export function applySmsMarkRead(
  prev: SmsThreadsResponse,
  vars: { thread_id?: string | null; message_id?: string | null; message_ids?: string[] },
): SmsThreadsResponse {
  const tid = vars.thread_id?.trim() || null;
  const mid = vars.message_id?.trim() || null;
  const idSet = vars.message_ids?.length ? new Set(vars.message_ids) : null;
  if (!tid && !mid && !idSet) return prev;
  let changed = false;
  const threads = prev.threads.map((t) => {
    if (!mid && !idSet && tid && t.thread_id !== tid) return t;
    let tChanged = false;
    const messages = t.messages.map((m) => {
      const match = idSet ? idSet.has(m.id) : mid ? m.id === mid : tid === t.thread_id;
      if (match && m.unread) {
        tChanged = true;
        return { ...m, unread: false };
      }
      return m;
    });
    if (!tChanged) return t;
    changed = true;
    return { ...t, messages, unread_count: messages.filter((m) => m.unread).length };
  });
  if (!changed) return prev;
  return { total_unread: threads.reduce((acc, t) => acc + t.unread_count, 0), threads };
}

function useIsDesktop(): boolean {
  const [isDesktop, setIsDesktop] = useState(() =>
    typeof window !== "undefined" && typeof window.matchMedia === "function"
      ? window.matchMedia("(min-width: 1024px)").matches
      : false,
  );
  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const mq = window.matchMedia("(min-width: 1024px)");
    const onChange = (e: MediaQueryListEvent) => setIsDesktop(e.matches);
    setIsDesktop(mq.matches);
    mq.addEventListener("change", onChange);
    return () => mq.removeEventListener("change", onChange);
  }, []);
  return isDesktop;
}

export function SmsTab({
  onRequestConfirm,
  onToast,
}: {
  onRequestConfirm: (prompt: ConfirmPrompt) => void;
  onToast: (msg: string) => void;
}) {
  const queryClient = useQueryClient();
  const searchString = useSearch();
  const isDesktop = useIsDesktop();
  const smsQuery = useQuery({ queryKey: ["sms-threads"], queryFn: routerApi.getSmsThreads });
  const simSlotQuery = useQuery({ queryKey: ["modem-sim-slot"], queryFn: routerApi.getSimSlot });
  const markingThreadsRef = useRef<Map<string, string>>(new Map());
  const forwardingRef = useRef<HTMLDivElement>(null);
  const [selectedThreadId, setSelectedThreadId] = useState<string | null>(null);
  const [composingNew, setComposingNew] = useState(false);
  const [mobileShowChat, setMobileShowChat] = useState(false);
  const [showForwarding, setShowForwarding] = useState(
    () =>
      typeof window !== "undefined" && new URLSearchParams(window.location.search).get("forwarding") === "1",
  );
  const [search, setSearch] = useState("");
  const [recipient, setRecipient] = useState("");
  const [body, setBody] = useState("");
  const [slotOverride, setSlotOverride] = useState<0 | 1 | null>(null);
  const smsSlot: 0 | 1 | null = slotOverride ?? simSlotQuery.data?.slot ?? null;

  const threads = smsQuery.data?.threads ?? [];
  const q = search.trim().toLowerCase();
  const filteredThreads = threads.filter(
    (t) =>
      !q || t.address.toLowerCase().includes(q) || t.messages.some((m) => m.body.toLowerCase().includes(q)),
  );
  const activeThread = composingNew
    ? null
    : (threads.find((t) => t.thread_id === selectedThreadId) ?? threads[0] ?? null);

  const { mutate: markRead } = useMutation({
    mutationFn: ({ thread_id }: { thread_id: string; unreadIds: string[]; sig: string }) =>
      routerApi.markSmsRead({ thread_id }),
    onSuccess: (updated, vars) => {
      if (markingThreadsRef.current.get(vars.thread_id) === vars.sig) {
        markingThreadsRef.current.delete(vars.thread_id);
      }
      let diverged = false;
      queryClient.setQueryData<SmsThreadsResponse>(["sms-threads"], (prev) => {
        if (!prev) return updated;
        const prevIds = new Set(prev.threads.flatMap((t) => t.messages.map((m) => m.id)));
        const updatedIds = new Set(updated.threads.flatMap((t) => t.messages.map((m) => m.id)));
        diverged = prevIds.size !== updatedIds.size || [...prevIds].some((id) => !updatedIds.has(id));
        return diverged ? applySmsMarkRead(prev, { message_ids: vars.unreadIds }) : updated;
      });
      if (diverged) {
        void queryClient.invalidateQueries({ queryKey: ["sms-threads"] });
      }
    },
    onError: (_err, vars) => {
      if (markingThreadsRef.current.get(vars.thread_id) === vars.sig) {
        markingThreadsRef.current.delete(vars.thread_id);
      }
      void queryClient.invalidateQueries({ queryKey: ["sms-threads"] });
    },
  });

  const triggerMarkRead = useCallback(
    (thr: SmsThreadsResponse["threads"][number]) => {
      const unreadIds = thr.messages.filter((m) => m.unread).map((m) => m.id);
      if (unreadIds.length === 0) return;
      const sig = unreadIds.join(",");
      if (markingThreadsRef.current.get(thr.thread_id) === sig) return;
      markingThreadsRef.current.set(thr.thread_id, sig);
      queryClient.setQueryData<SmsThreadsResponse>(["sms-threads"], (prev) =>
        prev ? applySmsMarkRead(prev, { message_ids: unreadIds }) : prev,
      );
      markRead({ thread_id: thr.thread_id, unreadIds, sig });
    },
    [markRead, queryClient],
  );

  useEffect(() => {
    if (new URLSearchParams(searchString).get("forwarding") === "1") {
      setShowForwarding(true);
    }
  }, [searchString]);

  useEffect(() => {
    if (showForwarding) {
      forwardingRef.current?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    }
  }, [showForwarding]);

  useEffect(() => {
    if (!composingNew && !selectedThreadId && threads[0]) {
      setSelectedThreadId(threads[0].thread_id);
      setRecipient(threads[0].address);
    }
  }, [composingNew, selectedThreadId, threads]);

  useEffect(() => {
    if (!composingNew && activeThread && activeThread.unread_count > 0 && (mobileShowChat || isDesktop)) {
      triggerMarkRead(activeThread);
    }
  }, [activeThread, composingNew, isDesktop, mobileShowChat, triggerMarkRead]);

  const sendMut = useApiMutation({
    mutationFn: routerApi.sendSms,
    onSuccess: (msg) => {
      queryClient.setQueryData<SmsThreadsResponse>(["sms-threads"], (prev) => {
        if (!prev) return prev;
        const idx = prev.threads.findIndex((t) => t.address === msg.address || t.thread_id === msg.thread_id);
        const nextThreads = [...prev.threads];
        if (idx >= 0) {
          nextThreads[idx] = {
            ...nextThreads[idx],
            last_message_at: msg.timestamp,
            messages: [...nextThreads[idx].messages, msg],
          };
        } else {
          nextThreads.unshift({
            thread_id: msg.thread_id,
            address: msg.address,
            last_message_at: msg.timestamp,
            unread_count: 0,
            latest_otp_code: null,
            messages: [msg],
          });
        }
        return { ...prev, threads: nextThreads };
      });
      setComposingNew(false);
      setSelectedThreadId(msg.thread_id);
      setRecipient(msg.address);
      setBody("");
      onToast("Message sent.");
    },
    onToast,
    errorFallback: "Failed to send message.",
  });

  const deleteMut = useApiMutation({
    mutationFn: routerApi.deleteSms,
    onSuccess: (_res, vars) => {
      let nextData: SmsThreadsResponse | undefined;
      queryClient.setQueryData<SmsThreadsResponse>(["sms-threads"], (prev) => {
        if (!prev) return prev;
        nextData = applySmsDelete(prev, vars);
        return nextData;
      });
      if (
        (vars.thread_id && selectedThreadId === vars.thread_id) ||
        (selectedThreadId !== null &&
          nextData !== undefined &&
          !nextData.threads.some((t) => t.thread_id === selectedThreadId))
      ) {
        setSelectedThreadId(null);
        setMobileShowChat(false);
      }
      onToast("Message removed.");
    },
    onToast,
    errorFallback: "Failed to delete message.",
  });

  const handleSend = (e: FormEvent) => {
    e.preventDefault();
    const targetAddr = (composingNew ? recipient : activeThread?.address || recipient).trim();
    if (!targetAddr || !body.trim()) return onToast("Enter a recipient and message.");
    sendMut.mutate({
      recipient: targetAddr,
      body: body.trim(),
      ...(smsSlot !== null ? { slot: smsSlot } : {}),
    });
  };

  const unreadTotal = smsQuery.data?.total_unread ?? 0;

  return (
    <div className="space-y-5">
      <div className="grid grid-cols-1 gap-5 lg:grid-cols-[minmax(330px,350px)_minmax(0,1fr)]">
        <SmsConversationList
          threads={threads}
          filteredThreads={filteredThreads}
          activeThreadId={activeThread?.thread_id ?? null}
          composingNew={composingNew}
          unreadTotal={unreadTotal}
          mobileShowChat={mobileShowChat}
          showForwarding={showForwarding}
          search={search}
          isPending={smsQuery.isPending}
          isError={smsQuery.isError}
          hasData={Boolean(smsQuery.data)}
          onRetry={() => void smsQuery.refetch()}
          onToggleForwarding={() => setShowForwarding((prev) => !prev)}
          onNewMessage={() => {
            setComposingNew(true);
            setRecipient("");
            setBody("");
            setMobileShowChat(true);
          }}
          onSearchChange={setSearch}
          onSelectThread={(thr) => {
            setComposingNew(false);
            setSelectedThreadId(thr.thread_id);
            setRecipient(thr.address);
            setMobileShowChat(true);
            if (thr.unread_count > 0) triggerMarkRead(thr);
          }}
        />

        <SmsThreadPane
          activeThread={activeThread}
          mobileShowChat={mobileShowChat}
          recipient={recipient}
          body={body}
          slot={smsSlot}
          isDeleting={deleteMut.isPending}
          isSending={sendMut.isPending}
          onBack={() => setMobileShowChat(false)}
          onRecipientChange={setRecipient}
          onBodyChange={setBody}
          onSlotChange={setSlotOverride}
          onSend={handleSend}
          onDeleteMessage={(id) => deleteMut.mutate({ id })}
          onDeleteThread={async (threadId) => {
            await deleteMut.mutateAsync({ thread_id: threadId });
          }}
          onRequestConfirm={onRequestConfirm}
          onToast={onToast}
        />
      </div>

      {showForwarding && (
        <div ref={forwardingRef}>
          <SmsForwardingSection onToast={onToast} />
        </div>
      )}
    </div>
  );
}
