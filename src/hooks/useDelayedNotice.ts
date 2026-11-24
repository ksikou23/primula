import { useEffect, useState } from "react";

export function useDelayedNotice(active: boolean, key?: number): boolean {
  const [visible, setVisible] = useState<{ key: number | undefined } | null>(null);

  useEffect(() => {
    if (!active) {
      setVisible(null);
      return;
    }
    const timer = setTimeout(() => setVisible({ key }), 3000);
    return () => clearTimeout(timer);
  }, [active, key]);

  return active && visible !== null && visible.key === key;
}
