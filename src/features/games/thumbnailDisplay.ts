import type { ThumbnailSource } from "../../settings";

export function thumbnailDisplay(source: ThumbnailSource | null, wide: boolean) {
  if (source === "fanza") return "cover";
  if (source === "exe") return "icon";
  return wide ? "wide" : "portrait";
}
