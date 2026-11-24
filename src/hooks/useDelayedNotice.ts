import { useEffect, useState } from "react";

export function useDelayedNotice(active: boolean, key?: number, delay = 3000): boolean {
  const [visible, setVisible] = useState<{ key: number | undefined } | null>(null);

  useEffect(() => {
    if (!active) {
      setVisible(null);
      return;
    }
    const timer = setTimeout(() => setVisible({ key }), delay);
    return () => clearTimeout(timer);
  }, [active, key, delay]);

  return active && visible !== null && visible.key === key;
}
