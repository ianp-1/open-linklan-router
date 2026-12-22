import { X } from "lucide-react";
import {
  createContext,
  lazy,
  type ReactNode,
  Suspense,
  useCallback,
  useContext,
  useEffect,
  useState,
} from "react";
import type { ConfirmPrompt } from "@/api/types";

const ConfirmDialog = lazy(() => import("@/components/ConfirmDialog"));

type ShowToastFn = (message: string) => void;
type RequestConfirmFn = (prompt: ConfirmPrompt) => void;

const ToastContext = createContext<ShowToastFn | null>(null);
const ConfirmContext = createContext<RequestConfirmFn | null>(null);

export function ConsoleUiProvider({ children }: { children: ReactNode }) {
  const [confirmPrompt, setConfirmPrompt] = useState<ConfirmPrompt | null>(null);
  const [confirmMounted, setConfirmMounted] = useState(false);
  const [toast, setToast] = useState<string | null>(null);

  useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(() => setToast(null), 4000);
    return () => clearTimeout(timer);
  }, [toast]);

  const showToast = useCallback<ShowToastFn>((message) => setToast(message), []);
  const requestConfirm = useCallback<RequestConfirmFn>((prompt) => {
    setConfirmMounted(true);
    setConfirmPrompt(prompt);
  }, []);

  return (
    <ToastContext.Provider value={showToast}>
      <ConfirmContext.Provider value={requestConfirm}>
        {children}

        {confirmMounted && (
          <Suspense fallback={null}>
            <ConfirmDialog prompt={confirmPrompt} onClose={() => setConfirmPrompt(null)} />
          </Suspense>
        )}

        {toast && (
          <div
            role="status"
            aria-live="polite"
            className="smooth-shadow-ring-md fixed right-4 bottom-4 left-4 z-50 flex items-center justify-between gap-3 rounded-lg bg-card px-4 py-2.5 text-[0.8125rem] font-medium text-foreground sm:right-5 sm:bottom-5 sm:left-auto sm:max-w-md"
          >
            <span>{toast}</span>
            <button
              type="button"
              onClick={() => setToast(null)}
              aria-label="Dismiss notification"
              className="inline-flex min-h-11 min-w-11 shrink-0 items-center justify-center rounded-md p-1 text-muted-foreground hover:bg-muted hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:min-h-8 sm:min-w-8"
            >
              <X className="size-4" strokeWidth={1.75} />
            </button>
          </div>
        )}
      </ConfirmContext.Provider>
    </ToastContext.Provider>
  );
}

export function useToast(): ShowToastFn {
  const ctx = useContext(ToastContext);
  if (!ctx) throw new Error("useToast must be used within ConsoleUiProvider");
  return ctx;
}

export function useConfirmPrompt(): RequestConfirmFn {
  const ctx = useContext(ConfirmContext);
  if (!ctx) throw new Error("useConfirmPrompt must be used within ConsoleUiProvider");
  return ctx;
}
