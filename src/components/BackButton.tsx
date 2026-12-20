import { useEffect, useRef } from "react";
import { ArrowLeft } from "lucide-react";
import { Button } from "@/components/ui/button";

/** Goes back to the screen before, as the mouse's back button and Alt+Left do while it is shown. */
export function BackButton({ label, onBack }: { label: string; onBack: () => void }) {
  const onBackRef = useRef(onBack);
  useEffect(() => {
    onBackRef.current = onBack;
  });

  useEffect(() => {
    function goBack(event: Event) {
      event.preventDefault();
      // An open dialog or menu is to be closed first.
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"], [role="listbox"]')) return;
      onBackRef.current();
    }
    function onMouseUp(event: MouseEvent) {
      if (event.button === 3) goBack(event);
    }
    function onKeyDown(event: KeyboardEvent) {
      if (event.key === "ArrowLeft" && event.altKey && !event.ctrlKey && !event.shiftKey && !event.metaKey)
        goBack(event);
    }
    window.addEventListener("mouseup", onMouseUp);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mouseup", onMouseUp);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, []);

  return (
    <Button type="button" variant="outline" size="sm" aria-keyshortcuts="Alt+ArrowLeft" onClick={onBack}>
      <ArrowLeft aria-hidden="true" />
      {label}
    </Button>
  );
}
