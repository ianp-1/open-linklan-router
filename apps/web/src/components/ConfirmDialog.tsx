import type { ConfirmPrompt } from "@/api/types";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@/components/ui/alert-dialog";

export default function ConfirmDialog({
  prompt,
  onClose,
}: {
  prompt: ConfirmPrompt | null;
  onClose: () => void;
}) {
  return (
    <AlertDialog open={Boolean(prompt)} onOpenChange={(open) => !open && onClose()}>
      <AlertDialogContent>
        <AlertDialogHeader>
          <AlertDialogTitle>{prompt?.title}</AlertDialogTitle>
          <AlertDialogDescription>{prompt?.description}</AlertDialogDescription>
        </AlertDialogHeader>
        <AlertDialogFooter>
          <AlertDialogCancel onClick={onClose}>Cancel</AlertDialogCancel>
          <AlertDialogAction
            variant={prompt?.destructive ? "destructive" : "default"}
            onClick={() => {
              const action = prompt?.onConfirm;
              onClose();
              if (action) void Promise.resolve(action()).catch(() => {});
            }}
          >
            {prompt?.confirmLabel ?? "Confirm"}
          </AlertDialogAction>
        </AlertDialogFooter>
      </AlertDialogContent>
    </AlertDialog>
  );
}
