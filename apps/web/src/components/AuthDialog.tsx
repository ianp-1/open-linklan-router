import { Eye, EyeOff, Lock, ShieldCheck } from "lucide-react";
import { type FormEvent, useState } from "react";
import { ApiRequestError, routerApi } from "@/api/client";
import type { AuthMode } from "@/api/types";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { Switch } from "@/components/ui/switch";

export function formatAuthDialogTitle(mode: AuthMode, deviceName?: string | null): string {
  if (mode === "setup") return "Set Router Password";
  if (mode === "reauth") return "Session Expired";
  const name = deviceName?.trim();
  return name ? `Sign In to ${name}` : "Sign In to LA7-5G";
}

export function AuthDialog({
  mode,
  deviceName,
  onSuccess,
  onSwitchMode,
}: {
  mode: AuthMode;
  deviceName?: string | null;
  onSuccess: () => void;
  onSwitchMode: (mode: AuthMode) => void;
}) {
  const [password, setPassword] = useState("");
  const [confirmPassword, setConfirmPassword] = useState("");
  const [showPassword, setShowPassword] = useState(false);
  const [rememberMe, setRememberMe] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const open = mode === "login" || mode === "setup" || mode === "reauth";
  const isSetup = mode === "setup";
  const isReauth = mode === "reauth";

  const handleSubmit = async (e: FormEvent) => {
    e.preventDefault();
    setError(null);
    if (password.length < 8) return setError("Password must be at least 8 characters.");
    if (isSetup && password !== confirmPassword) return setError("Passwords do not match.");

    setSubmitting(true);
    try {
      if (isSetup) await routerApi.setupPassword(password, rememberMe);
      else await routerApi.login(password, rememberMe);
      setPassword("");
      setConfirmPassword("");
      setRememberMe(false);
      onSuccess();
    } catch (err) {
      if (err instanceof ApiRequestError) {
        if (err.status === 409 && isSetup) {
          setError("Admin password is already configured. Please sign in.");
          onSwitchMode("login");
        } else if (err.status === 429) {
          setError("Too many sign-in attempts. Wait a moment and try again.");
        } else {
          setError(err.message);
        }
      } else {
        setError("Unable to reach the router. Check your Wi-Fi or USB connection.");
      }
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Dialog open={open}>
      <DialogContent
        showCloseButton={false}
        onEscapeKeyDown={(e) => e.preventDefault()}
        onPointerDownOutside={(e) => e.preventDefault()}
        className="sm:max-w-[400px]"
      >
        <DialogHeader>
          <div className="flex items-center gap-2.5">
            <div className="flex size-9 items-center justify-center rounded-lg bg-accent text-accent-foreground">
              {isSetup ? (
                <ShieldCheck className="size-4" strokeWidth={1.75} aria-hidden="true" />
              ) : (
                <Lock className="size-4" strokeWidth={1.75} aria-hidden="true" />
              )}
            </div>
            <div>
              <DialogTitle className="text-balance">{formatAuthDialogTitle(mode, deviceName)}</DialogTitle>
              <DialogDescription className="text-pretty">
                {isSetup
                  ? "Create the local admin password for this router."
                  : isReauth
                    ? "Sign in again to continue. Unsaved changes on screen stay intact."
                    : "Enter your local router console password."}
              </DialogDescription>
            </div>
          </div>
        </DialogHeader>

        <form onSubmit={handleSubmit} className="flex flex-col gap-4 pt-1">
          <div className="space-y-1.5">
            <label
              htmlFor="router-auth-password"
              className="block text-[0.8125rem] font-medium text-foreground"
            >
              Admin Password
            </label>
            <div className="flex gap-2">
              <Input
                id="router-auth-password"
                type={showPassword ? "text" : "password"}
                autoComplete={isSetup ? "new-password" : "current-password"}
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder="Minimum 8 characters"
                minLength={8}
                maxLength={128}
                aria-invalid={Boolean(error)}
                aria-describedby={error ? "router-auth-error" : undefined}
                required
                autoFocus
                className="flex-1"
              />
              <Button
                type="button"
                variant="outline"
                size="icon"
                aria-label={showPassword ? "Hide password" : "Reveal password"}
                onClick={() => setShowPassword((prev) => !prev)}
                className="shrink-0"
              >
                {showPassword ? (
                  <EyeOff className="size-4" strokeWidth={1.75} aria-hidden="true" />
                ) : (
                  <Eye className="size-4" strokeWidth={1.75} aria-hidden="true" />
                )}
              </Button>
            </div>
          </div>

          {isSetup && (
            <div className="space-y-1.5">
              <label
                htmlFor="router-auth-confirm"
                className="block text-[0.8125rem] font-medium text-foreground"
              >
                Confirm Password
              </label>
              <Input
                id="router-auth-confirm"
                type={showPassword ? "text" : "password"}
                autoComplete="new-password"
                value={confirmPassword}
                onChange={(e) => setConfirmPassword(e.target.value)}
                placeholder="Repeat admin password"
                minLength={8}
                maxLength={128}
                aria-invalid={Boolean(error)}
                aria-describedby={error ? "router-auth-error" : undefined}
                required
              />
            </div>
          )}

          <div className="flex min-h-11 items-center justify-between gap-4 py-1">
            <div className="min-w-0">
              <label
                htmlFor="router-auth-remember"
                className="block cursor-pointer text-sm font-medium text-foreground"
              >
                Remember me
              </label>
              <label
                htmlFor="router-auth-remember"
                className="block cursor-pointer text-[0.8125rem] text-muted-foreground"
              >
                Stay signed in on this browser for 30 days.
              </label>
            </div>
            <Switch
              id="router-auth-remember"
              checked={rememberMe}
              disabled={submitting}
              onCheckedChange={setRememberMe}
            />
          </div>

          {error && (
            <p
              id="router-auth-error"
              role="alert"
              className="rounded-md bg-status-bad-soft px-3 py-2 text-[0.8125rem] font-medium text-status-bad"
            >
              {error}
            </p>
          )}

          <div className="flex flex-col gap-2.5 pt-1">
            <Button type="submit" disabled={submitting} className="w-full">
              {submitting ? "Verifying..." : isSetup ? "Save Password & Continue" : "Sign In"}
            </Button>
            {!isReauth && (
              <button
                type="button"
                onClick={() => {
                  setError(null);
                  onSwitchMode(isSetup ? "login" : "setup");
                }}
                className="min-h-11 rounded-md text-center text-[0.8125rem] font-medium text-primary-text hover:underline focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              >
                {isSetup ? "Already configured? Sign in instead" : "First boot? Set initial password"}
              </button>
            )}
          </div>
        </form>
      </DialogContent>
    </Dialog>
  );
}
