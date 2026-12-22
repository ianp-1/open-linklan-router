import { useMutation, useQueryClient } from "@tanstack/react-query";
import { notifyBootstrapMutation } from "@/hooks/sseCacheReducer";

export function useApiMutation<TData, TVars = void>({
  mutationFn,
  cacheKey,
  invalidate,
  onSuccess,
  onError,
  onToast,
  errorFallback,
}: {
  mutationFn: (vars: TVars) => Promise<TData>;
  cacheKey?: readonly unknown[];
  invalidate?: ReadonlyArray<readonly unknown[]>;
  onSuccess?: (data: TData, vars: TVars) => void;
  onError?: (err: unknown, vars: TVars) => void;
  onToast: (msg: string) => void;
  errorFallback: string;
}) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn,
    onSuccess: (data, vars) => {
      notifyBootstrapMutation(queryClient);
      if (cacheKey) queryClient.setQueryData(cacheKey, data);
      if (invalidate) {
        for (const key of invalidate) void queryClient.invalidateQueries({ queryKey: key });
      }
      onSuccess?.(data, vars);
    },
    onError: (err, vars) => {
      onError?.(err, vars);
      onToast(err instanceof Error ? err.message : errorFallback);
    },
  });
}
