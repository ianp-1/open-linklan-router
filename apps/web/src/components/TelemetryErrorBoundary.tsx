import { AlertTriangle, RotateCw } from "lucide-react";
import { Component, type ErrorInfo, type ReactNode } from "react";
import { Button } from "@/components/ui/button";
import { Card, CardContent, CardFooter, CardHeader, CardTitle } from "@/components/ui/card";
import { flushTelemetry, recordClientLog, redactTelemetryText } from "@/lib/telemetry";

interface TelemetryErrorBoundaryProps {
  children: ReactNode;
}

interface TelemetryErrorBoundaryState {
  hasError: boolean;
  errorMessage: string | null;
}

export class TelemetryErrorBoundary extends Component<
  TelemetryErrorBoundaryProps,
  TelemetryErrorBoundaryState
> {
  state: TelemetryErrorBoundaryState = {
    hasError: false,
    errorMessage: null,
  };

  static getDerivedStateFromError(error: Error): TelemetryErrorBoundaryState {
    return {
      hasError: true,
      errorMessage: error?.message || "Unexpected rendering error",
    };
  }

  componentDidCatch(error: Error, info: ErrorInfo): void {
    const errorName = error?.name || "Error";
    const errorMessage = error?.message || "Unexpected rendering error";
    const componentStack = info.componentStack ? redactTelemetryText(info.componentStack) : "";
    const route = typeof window !== "undefined" ? window.location.pathname : "/";

    recordClientLog("error", `React error boundary: ${errorName}: ${errorMessage}`, {
      "log.source": "react.error_boundary",
      "error.name": errorName,
      "error.message": errorMessage,
      "error.component_stack": componentStack,
      "ui.route": route,
    });
    void flushTelemetry();
  }

  private handleReload = (): void => {
    if (typeof window !== "undefined") {
      window.location.reload();
    }
  };

  render(): ReactNode {
    if (!this.state.hasError) {
      return this.props.children;
    }

    const safeMessage = this.state.errorMessage
      ? redactTelemetryText(this.state.errorMessage)
      : "An unexpected interface error occurred.";

    return (
      <div className="flex min-h-dvh w-full items-center justify-center bg-background p-6 text-foreground">
        <Card role="alert" className="w-full max-w-md border-status-bad/30">
          <CardHeader className="justify-start gap-3">
            <AlertTriangle
              className="size-5 shrink-0 text-status-bad"
              strokeWidth={1.75}
              aria-hidden="true"
            />
            <CardTitle>Console encountered an error</CardTitle>
          </CardHeader>
          <CardContent className="flex flex-col gap-4">
            <p className="text-sm text-muted-foreground">
              A rendering error interrupted the web console. Diagnostics have been queued if telemetry is
              enabled.
            </p>
            <p className="rounded-md bg-muted px-3 py-2 font-mono text-[0.8125rem] break-words text-foreground">
              {safeMessage}
            </p>
          </CardContent>
          <CardFooter className="justify-end">
            <Button type="button" onClick={this.handleReload}>
              <RotateCw className="size-4 shrink-0" strokeWidth={1.75} aria-hidden="true" />
              <span>Reload Console</span>
            </Button>
          </CardFooter>
        </Card>
      </div>
    );
  }
}
